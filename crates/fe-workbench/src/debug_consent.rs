//! Consent for the debug adapters extensions contribute (debugger record
//! `docs/decisions/r1b9dw3g0g-debugger.md` §3 "Extension-contributed
//! adapters", §13 Q1; card D15), under the rules `lsp`'s servers follow
//! ([`crate::lsp_consent`]; extensions record
//! `docs/decisions/vmtnmkay62-extensions-and-plugins.md` §8).
//!
//! An extension's `[contributes.debug_adapters.<name>]` ([`debug_adapters_kind`])
//! names a program Tenmoku spawns with the user's rights, outside any
//! sandbox, so none starts until the user consents to it:
//!
//! - **What's consented to.** An adapter's [`Invocation`], as a language
//!   server's is: the executable as the registry would find it, its
//!   arguments, the environment it sets, and the content of each file inside
//!   the extension's directory that its executable, arguments or
//!   environment name (as the variable's reader splits it: a preload list
//!   such as `LD_PRELOAD` at colons and spaces, `NODE_OPTIONS` word by word,
//!   a path list such as `PYTHONPATH` by entry, one reading, [`env_names`],
//!   serving anchoring, hashing and watching alike; a directory by every
//!   file under it and every symlinked folder's mapping; each through every
//!   link on the way to where it ends, a file's too). A JVM class,
//!   module or library path and Ruby's `-I` and `-r` are read by where they
//!   stand ([`readings`], one parser for the three too): every class path
//!   entry is the extension's if relative and hashed wherever it is, a
//!   `dir/*` by each jar in `dir`; and a `-r` name is hashed as the file
//!   Ruby's lookup finds for it ([`ruby_require`]), or, if the invocation's
//!   folders hold none, flagged [`UNRESOLVED_NAME`] and unverifiable. What
//!   these lead to outside the extension, which kiln doesn't watch, is
//!   watched here ([`outside_files`]). What
//!   it names inside that directory is written by absolute path
//!   ([`anchored`]), so the adapter reads the files hashed whatever folder
//!   it starts in. All of it is read in a read-only snapshot of the package
//!   ([`PACKAGES`], [`crate::lsp_consent::lsp_consent_snapshot`]), and shown
//!   as installed. An interpreter's is flagged
//!   ([`Invocation::runs_arbitrary_code`]). Its transport, languages and
//!   `type`s don't change what runs, so aren't part of it.
//! - **Withheld until granted.** [`set_extension_adapters`] works out each
//!   adapter's invocation off the main thread; the sessions' registry then
//!   gets only those granted ([`handed_adapters`]). One with no decision, a
//!   declined one, or a granted one whose invocation changed, through an
//!   update or a hot reload, is [pending](pending_adapter_consents) until
//!   [granted](grant_extension_adapter) or [declined](decline_extension_adapter),
//!   which the active window asks the user ([`crate::lsp_consent_prompt`]).
//!   One no longer given, or given changed, and every grant of a consent
//!   file replaced, is withdrawn at once, before that work; so is one of an
//!   extension kiln disables, of a workspace folder whose trust is
//!   withdrawn, or of a workspace kiln no longer has loaded, as that
//!   happens, before kiln has hashed the files again. A withdrawal drops the
//!   evaluation under way, and an evaluation's result keeps only adapters
//!   still given whose extension is still on disk.
//! - **A change asks again.** A granted adapter whose invocation changed is
//!   handed, and runs, as it was granted until the user decides.
//! - **Run from the snapshot.** A granted adapter is handed as [`bound`] has
//!   it: each path it names in its package is the snapshot's of the package
//!   granted, by the rebasing the language servers' gate uses ([`Package`]).
//!   So what the installed directory holds by then, even between a check and
//!   the launch, isn't what runs. The snapshot is held while its process
//!   runs ([`Running`]). One that names the installed directory some way that
//!   can't be rebased can't be granted.
//! - **Every launch is checked.** The registry holds each handed spec to the
//!   grant as it resolves it for a start ([`fe_dap::registry::ExtensionCheck`]),
//!   so a start that would run something else is [refused](fe_dap::Status::Refused)
//!   in words; and the launcher of a session whose adapter the registry
//!   held to its grant ([`fe_dap::Registry::held_to_consent`]) is
//!   [gated](gate) with the extension's spec it resolved, so each of its
//!   launches, a relaunch too, runs only while that spec (never the grant's
//!   own record) is the one that runs the invocation the adapter is granted
//!   now from its snapshot, the snapshot, hashed again, is the package
//!   granted, what the invocation names outside it is as it was, and its
//!   extension is still installed. A refusal of a granted adapter works the
//!   adapters out again, so the change is asked about.
//!   A folder link pointed elsewhere, even at an empty folder or at the
//!   very files another led to, reaches here from kiln's watching (its
//!   fingerprint records the folder links along each path
//!   [`adapter_files`] lists, the links and named folders among them).
//!   Where each path a hash went through led is kept too ([`Links`]) and
//!   looked at again at each start and wherever the consents are listed,
//!   so such an adapter is asked about before kiln's reload arrives.
//! - **Decisions persist** in [`DEBUG_CONSENT_FILE`] in the state directory
//!   ([`set_debug_consent_file`]), apart from the language servers' file:
//!   the last decision for each (canonical extension directory, adapter
//!   name), granted or declined, and the invocation it was for, written
//!   before the decision returns, under a lock and atomically. A declined
//!   invocation isn't asked about again until it changes.
//! - **Workspace extensions** reach here only while their folder is trusted
//!   (kiln loads them only then, `crates/fastedit/src/config.rs`
//!   `WORKSPACE_KINDS`), and are keyed by their own directories, so a grant
//!   to a user's adapter of the same name doesn't cover them.
//!
//! Written beside `lsp_consent.rs` rather than generalising it: the two
//! share [`Invocation`] (which flags interpreters), the package's hash, its
//! snapshots and the rebasing onto them, and [`Decision`]. The invocation is built here, not by [`Invocation::of`],
//! so what an adapter names is only ever read by a reader that doesn't
//! block on a FIFO ([`file_hash`]). Language servers' gate also tracks
//! each root's last launch to restart it under a new grant, while a debug
//! session is started afresh each time, so there's nothing to restart.
//!
//! [`DebugConsent`] is a [`Global`] that changes with each of these, so a
//! view can follow it with `cx.observe_global::<DebugConsent>`.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use fe_config::debug_settings::DebugTransport;
use fe_dap::{
    AdapterIo, AdapterLauncher, AdapterProcess, AdapterSpec, AdapterTransport, ExitInfo,
    LaunchCancel,
    registry::{ExtensionCheck, find_program},
};
use fe_lsp::LoginPath;
use gpui::{App, AppContext as _, Global, Task};
use kiln::core::{
    AppKind, ExtensionSet, Manifest,
    extension::{ExtensionSource, MANIFEST_FILE},
};
use kiln_core::{
    platform::{WriteOptions, create_private_dir, private, write_atomic},
    watch::ConfigWatcher,
};
use kiln_l10n::{tr, verbatim};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};

use crate::lsp_consent::{
    Decision, Invocation, PACKAGE_INCOMPLETE, hash_file,
    lsp_consent_snapshot::{
        Held as HeldSnapshot, LIST_SEPARATOR, Named, Package, Running, Session, Snapshots, Store,
        resolve,
    },
    package_hash, spelling_in_package, stays_inside, under, workspace_tree_hash,
};

/// The consent file's name in the state directory.
pub const DEBUG_CONSENT_FILE: &str = "extensions-debug-consent.toml";

/// The store of the packages' snapshots, apart from the language servers', as
/// each is collected by what its own consent file grants.
const PACKAGES: Store = Store {
    dir: "extensions-debug-packages",
    granted: granted_packages,
};

/// The `contributes` key of an extension's debug adapters.
pub const DEBUG_ADAPTERS_KIND: &str = "debug_adapters";

/// The consent file's header.
const HEADER: &str = "\
# The debug adapters your extensions contribute that you allowed or
# refused to start, each with exactly what it runs. Remove an entry to be
# asked again.

";

/// The `[contributes.debug_adapters.<name>]` kind: a table of adapters by
/// name, each with a `command` and optional `args`, `env`, `transport`
/// (`stdio` or `tcp`, with `${port}` in `args`), `languages` and `types`.
/// For the user's extensions and a trusted workspace's alike.
pub fn debug_adapters_kind() -> AppKind {
    let strings = json!({ "type": "array", "items": { "type": "string" } });
    AppKind {
        name: DEBUG_ADAPTERS_KIND,
        schema: json!({
            "type": "object",
            "additionalProperties": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "minLength": 1 },
                    "args": strings,
                    "env": { "type": "object", "additionalProperties": { "type": "string" } },
                    "transport": { "enum": ["stdio", "tcp"] },
                    "languages": strings,
                    "types": strings,
                },
                "required": ["command"],
                "additionalProperties": false,
            },
        }),
    }
}

/// One `[contributes.debug_adapters.<name>]` table.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Contribution {
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    transport: Option<DebugTransport>,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    types: Vec<String>,
}

/// A debug adapter an extension contributes, as the host gives it to
/// [`set_extension_adapters`].
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionAdapter {
    pub extension_id: String,
    /// The name people see.
    pub extension_name: String,
    /// As `major.minor.patch`.
    pub extension_version: String,
    /// Its SPDX expression.
    pub extension_license: String,
    /// The extension's directory, absolute.
    pub extension_dir: PathBuf,
    /// A relative `command` with a `/` is under `extension_dir`.
    pub spec: AdapterSpec,
    /// A trusted workspace folder's own extension's, at
    /// `<folder>/.<app>/extensions/<dir>`: withdrawn as soon as the folder
    /// isn't trusted.
    pub workspace: bool,
}

/// The debug adapters the extensions of `set` contribute, in their order:
/// each table of their `debug_adapters`, by name, with where its extension
/// is installed. A relative command with a `/` is the extension's own
/// program, under its directory. One that doesn't read (which the kind's
/// schema leaves to a hand-made manifest's oddities) is logged and left
/// out.
pub fn extension_adapters(set: &ExtensionSet) -> Vec<ExtensionAdapter> {
    let mut adapters = Vec::new();
    for (source, manifest) in set.sourced() {
        let Some(table) = (manifest.app.get(DEBUG_ADAPTERS_KIND)).and_then(toml::Value::as_table)
        else {
            continue;
        };
        for (name, value) in table {
            let contribution = match value.clone().try_into::<Contribution>() {
                Ok(contribution) => contribution,
                Err(error) => {
                    log::warn!(
                        "extension {}'s debug adapter {name} is left out: {error}",
                        manifest.id
                    );
                    continue;
                }
            };
            let (major, minor, patch) = manifest.version;
            adapters.push(ExtensionAdapter {
                extension_id: manifest.id.clone(),
                extension_name: manifest.name.clone(),
                extension_version: format!("{major}.{minor}.{patch}"),
                extension_license: manifest.license.expr.clone(),
                extension_dir: manifest.dir.clone(),
                spec: contributed_spec(name, contribution, &manifest.dir),
                workspace: source == ExtensionSource::Workspace,
            });
        }
    }
    adapters
}

/// The spec `contribution` gives the adapter `name` of the extension in `dir`.
fn contributed_spec(name: &str, contribution: Contribution, dir: &Path) -> AdapterSpec {
    let Contribution {
        command,
        args,
        env,
        transport,
        languages,
        types,
    } = contribution;
    AdapterSpec {
        args,
        env: env.into_iter().collect(),
        transport: match transport {
            Some(DebugTransport::Tcp) => AdapterTransport::Tcp,
            Some(DebugTransport::Stdio) | None => AdapterTransport::Stdio,
        },
        languages,
        types,
        ..AdapterSpec::new(name, in_extension(Path::new(&command), dir))
    }
}

/// `command` as the extension in `dir` names it: one relative with a `/`
/// (not starting with `~`) is under `dir`, else it's as written.
fn in_extension(command: &Path, dir: &Path) -> PathBuf {
    let text = command.as_os_str().as_encoded_bytes();
    let has_separator = text.contains(&b'/') || (cfg!(windows) && text.contains(&b'\\'));
    if has_separator && command.is_relative() && !text.starts_with(b"~") {
        dir.join(command)
    } else {
        command.to_owned()
    }
}

/// The files `manifest`'s debug adapters may run or load: each command,
/// argument and `--flag=value`'s value that names a path, each name an
/// environment variable's value holds ([`env_names`], the one reading
/// anchoring and hashing use too), and the files under a directory one of
/// those names, symlinked folders inside the extension followed. kiln
/// keeps those that are files inside the extension's directory, so a
/// change to one loads the adapters again, and its consent is asked for
/// again.
pub fn adapter_files(manifest: &Manifest) -> Vec<PathBuf> {
    let Some(table) = (manifest.app.get(DEBUG_ADAPTERS_KIND)).and_then(toml::Value::as_table)
    else {
        return Vec::new();
    };
    let mut named = Vec::new();
    for value in table.values() {
        let Ok(contribution) = value.clone().try_into::<Contribution>() else {
            continue;
        };
        named.push(PathBuf::from(&contribution.command));
        let runtime = runtime_of_command(Path::new(&contribution.command));
        named.extend(
            arg_names(&contribution.args, runtime)
                .into_iter()
                .map(PathBuf::from),
        );
        for (variable, value) in &contribution.env {
            named.extend(env_names(variable, value).into_iter().map(PathBuf::from));
        }
        let env: Vec<(String, String)> = contribution.env.into_iter().collect();
        named.extend(contextual_files(
            runtime,
            &contribution.args,
            &env,
            &manifest.dir,
        ));
    }
    named.retain(|file| !file.as_os_str().is_empty());
    let Ok(dir) = dunce::canonicalize(&manifest.dir) else {
        return named;
    };
    let mut files = Vec::new();
    for name in named {
        let name = PathBuf::from(without_wildcard(&name.to_string_lossy()));
        match dunce::canonicalize(manifest.dir.join(&name)) {
            Ok(path) if path.starts_with(&dir) && path.is_dir() => {
                // The folder itself too, so kiln checks the links along it
                // even when nothing under it is a file.
                files.push(name.clone());
                files_through(&name, &path, &dir, &mut files);
            }
            _ => files.push(name),
        }
    }
    files
}

/// Each file under the canonical folder `canonical`, reached as `through`
/// (a path under the extension's directory that may pass through
/// symlinks), by its path through `through`, each folder walked once
/// ([`tree_files`]); and each symlinked folder under it, by its own path,
/// with one file under where it leads, by its path through the link. kiln
/// checks each listed path's folder links and what they read, and the file
/// it leads to, so pointing a link elsewhere, even at an empty folder or at
/// the very files another led to, is a change kiln's reload sees and tells
/// the app of. As many paths as there are files and links, however the
/// links branch.
fn files_through(through: &Path, canonical: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let listed = tree_files(canonical, dir);
    let mut files: Vec<&PathBuf> = (listed.iter())
        .filter_map(|(_, file)| match file {
            TreeFile::Inside(file) => Some(file),
            _ => None,
        })
        .collect();
    files.sort();
    for (name, file) in &listed {
        match file {
            TreeFile::Inside(_) => out.push(through.join(name)),
            TreeFile::Alias(target) => {
                out.push(through.join(name));
                let first = files.partition_point(|file| *file < target);
                if let Some(file) = files.get(first).filter(|file| file.starts_with(target))
                    && let Ok(under) = file.strip_prefix(target)
                {
                    out.push(through.join(name).join(under));
                }
            }
            // Its own path, so kiln checks the link, wherever it leads.
            TreeFile::Outside(_)
            | TreeFile::Dangling(_)
            | TreeFile::Special(_)
            | TreeFile::Unreadable => out.push(through.join(name)),
        }
    }
}

/// Each name `args`, the arguments of a program of `runtime`, may hold
/// for a file ([`file_names`]).
fn arg_names(args: &[String], runtime: Runtime) -> Vec<String> {
    file_names(args, runtime)
}

/// The program a command runs, by its name, as far as it reads file names
/// in its own way ([`word_parts`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Runtime {
    /// `java` and its kin: `-javaagent:`, `@argfile`s, class paths.
    Jvm,
    Node,
    /// Attached `-I<dir>`.
    Perl,
    /// `-I<dirs>` and `-r<name>` ([`ruby_readings`]).
    Ruby,
    Other,
}

/// The runtime `command` runs, by its file name: `java`, `node`, `perl`,
/// `ruby` and their versioned names.
fn runtime_of_command(command: &Path) -> Runtime {
    let name = (command.file_name().and_then(|name| name.to_str())).unwrap_or_default();
    let name = name.strip_suffix(".exe").unwrap_or(name);
    let unversioned = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
    match unversioned {
        "java" | "javaw" | "jdb" => Runtime::Jvm,
        "node" | "nodejs" => Runtime::Node,
        "perl" => Runtime::Perl,
        "ruby" => Runtime::Ruby,
        _ => Runtime::Other,
    }
}

/// The runtime that reads the options variable `variable`.
fn runtime_of_variable(variable: &str) -> Runtime {
    match variable {
        "NODE_OPTIONS" => Runtime::Node,
        "JAVA_TOOL_OPTIONS" | "_JAVA_OPTIONS" | "JDK_JAVA_OPTIONS" => Runtime::Jvm,
        "PERL5OPT" => Runtime::Perl,
        "RUBYOPT" => Runtime::Ruby,
        _ => Runtime::Other,
    }
}

/// Variables listing libraries for the dynamic loader to load first:
/// separated by colons or spaces, mixed (glibc's `LD_PRELOAD`), a name with
/// a `/` relative to the folder the program starts in.
/// `DYLD_INSERT_LIBRARIES` is read so too; dyld itself splits it at colons
/// only, so its colon entries are hashed and watched as well
/// ([`env_names`]).
const PRELOAD_VARIABLES: &[&str] = &["LD_PRELOAD", "DYLD_INSERT_LIBRARIES"];

/// Loader lists separated by colons only (glibc's `LD_AUDIT`), read as
/// preload lists otherwise.
const COLON_PRELOAD_VARIABLES: &[&str] = &["LD_AUDIT"];

/// Variables holding a command line's options, word by word, any of them
/// a file (`--require ./hook.js`, `-javaagent:x.jar` aside).
const OPTION_VARIABLES: &[&str] = &[
    "NODE_OPTIONS",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "PERL5OPT",
    "RUBYOPT",
];

/// Variables that are path lists whose relative entries are under the
/// folder the program starts in.
const PATH_VARIABLES: &[&str] = &[
    "PATH",
    "PYTHONPATH",
    "NODE_PATH",
    "LD_LIBRARY_PATH",
    "DYLD_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH",
    "CLASSPATH",
    "PERL5LIB",
    "RUBYLIB",
    "GEM_PATH",
];

/// How a variable's value names files.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EnvKind {
    /// [`PRELOAD_VARIABLES`].
    Preload,
    /// [`COLON_PRELOAD_VARIABLES`].
    ColonPreload,
    /// [`OPTION_VARIABLES`].
    Options,
    /// [`PATH_VARIABLES`].
    PathList,
    /// Any other, read as a path list whose entries are anchored only
    /// when they name something in the extension.
    Other,
}

fn env_kind(variable: &str) -> EnvKind {
    if PRELOAD_VARIABLES.contains(&variable) {
        EnvKind::Preload
    } else if COLON_PRELOAD_VARIABLES.contains(&variable) {
        EnvKind::ColonPreload
    } else if OPTION_VARIABLES.contains(&variable) {
        EnvKind::Options
    } else if PATH_VARIABLES.contains(&variable) {
        EnvKind::PathList
    } else {
        EnvKind::Other
    }
}

/// Where in `value`, the value of the environment variable `variable`
/// (not an options variable, [`option_words`]), each name it holds is, by
/// byte range, as the program reading the variable splits it: a preload
/// list at colons and spaces alike (glibc's separators, and only those),
/// any other at the path list separator, each entry whole, spaces and all.
/// Neither takes quotes.
fn split_names(kind: EnvKind, value: &str) -> Vec<std::ops::Range<usize>> {
    // glibc splits `LD_PRELOAD` at spaces and colons, and only those.
    let separates = |c: char| match kind {
        EnvKind::Preload => c == LIST_SEPARATOR || c == ' ',
        EnvKind::Options => c == ' ',
        EnvKind::ColonPreload | EnvKind::PathList | EnvKind::Other => c == LIST_SEPARATOR,
    };
    let mut names = Vec::new();
    let mut start = 0;
    for (at, c) in value.char_indices().chain([(value.len(), ' ')]) {
        if at < value.len() && !separates(c) {
            continue;
        }
        if start < at {
            names.push(start..at);
        }
        start = at + c.len_utf8();
    }
    names
}

/// How an options variable's reader quotes a word.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Quoting {
    /// Node's `NODE_OPTIONS`: double quotes, and inside them a backslash
    /// takes the next character as it is.
    Node,
    /// The JVM's: single or double quotes, no escapes.
    Jvm,
    /// None: words split at white space (`PERL5OPT`, `RUBYOPT`).
    Plain,
}

fn quoting(variable: &str) -> Quoting {
    match variable {
        "NODE_OPTIONS" => Quoting::Node,
        "JAVA_TOOL_OPTIONS" | "_JAVA_OPTIONS" | "JDK_JAVA_OPTIONS" => Quoting::Jvm,
        _ => Quoting::Plain,
    }
}

impl Quoting {
    /// Whether its reader ends a word at `c`, outside quotes: node only at
    /// a space (`node_options.cc`); the JVM (`arguments.cpp`, the
    /// launcher's `args.c`), Perl and Ruby at C's `isspace`: space, tab,
    /// line feed, vertical tab, form feed and carriage return. Rust's
    /// `is_ascii_whitespace` leaves the vertical tab out, so it isn't used.
    fn separates(self, c: char) -> bool {
        match self {
            Quoting::Node => c == ' ',
            Quoting::Jvm | Quoting::Plain => {
                matches!(c, ' ' | '\t' | '\n' | '\u{b}' | '\u{c}' | '\r')
            }
        }
    }
}

/// The words of an options variable's `value`, each decoded as its reader
/// decodes it ([`Quoting`]), with where it is in `value`: split at its
/// reader's separators outside quotes, the quotes and escapes taken out.
fn option_words(value: &str, quoting: Quoting) -> Vec<(String, std::ops::Range<usize>)> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut start = None;
    let mut quote: Option<char> = None;
    let mut chars = value.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match quote {
            Some(open) if c == open => quote = None,
            Some('"') if quoting == Quoting::Node && c == '\\' => {
                if let Some((_, next)) = chars.next() {
                    word.push(next);
                }
            }
            Some(_) => word.push(c),
            None if quoting.separates(c) => {
                if let Some(from) = start.take() {
                    words.push((std::mem::take(&mut word), from..at));
                }
            }
            None if (c == '"' && quoting != Quoting::Plain)
                || (c == '\'' && quoting == Quoting::Jvm) =>
            {
                quote = Some(c);
                start.get_or_insert(at);
            }
            None => {
                word.push(c);
                start.get_or_insert(at);
            }
        }
    }
    if let Some(from) = start {
        words.push((word, from..value.len()));
    }
    words
}

/// `word` encoded so [`option_words`] reads it back whole, as it is: as
/// it is if nothing in it needs quoting; for node, in double quotes with
/// backslashes and double quotes escaped; for the JVM, which has no
/// escapes, in adjacent quoted runs, each double quote in single quotes
/// and the rest in double quotes.
fn encode_word(word: &str, quoting: Quoting) -> String {
    let plain = !word.is_empty()
        && !(word.chars()).any(|c| quoting.separates(c) || matches!(c, '"' | '\'' | '\\'));
    if plain || quoting == Quoting::Plain {
        return word.to_owned();
    }
    match quoting {
        Quoting::Node => {
            let escaped = word.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{escaped}\"")
        }
        _ => {
            let mut out = String::new();
            let mut run = String::new();
            for c in word.chars() {
                if c == '"' {
                    if !run.is_empty() {
                        out.push_str(&format!("\"{run}\""));
                        run.clear();
                    }
                    out.push_str("'\"'");
                } else {
                    run.push(c);
                }
            }
            if !run.is_empty() || out.is_empty() {
                out.push_str(&format!("\"{run}\""));
            }
            out
        }
    }
}

/// A word's flag, `--flag=`, if it's a `--flag=value`, and the name it
/// holds: the value, else the whole word.
fn word_name(word: &str) -> (&str, &str) {
    match word.split_once('=') {
        Some((flag, _)) if flag.starts_with('-') => word.split_at(flag.len() + 1),
        _ => ("", word),
    }
}

/// JVM options whose value, up to an `=` and the agent's own options, is
/// a file the JVM loads: `-javaagent:x.jar=opts`, `-agentpath:x.so=opts`.
const JVM_FILE_OPTIONS: &[&str] = &["-javaagent:", "-agentpath:"];

/// JVM properties whose value is a file, and which an `=` before the file
/// name (`==file`, overriding rather than adding to the defaults) or a
/// `file:` URL may precede.
const JVM_FILE_PROPERTIES: &[&str] = &["-Djava.security.properties", "-Djava.security.policy"];

/// JVM properties and options holding a class or module path, as written
/// before it.
const JVM_CLASS_PATHS: &[&str] = &[
    "--class-path=",
    "--module-path=",
    "--upgrade-module-path=",
    "-Djava.class.path=",
    "-Djdk.module.path=",
    "-Xbootclasspath/a:",
    "-Xbootclasspath/p:",
];

/// The JVM property holding the folders of native libraries.
const JVM_LIBRARY_PATH: &str = "-Djava.library.path=";

/// JVM launcher options whose next argument is a class or module path.
const JVM_LIST_OPTIONS: &[&str] = &[
    "-cp",
    "-classpath",
    "--class-path",
    "-p",
    "--module-path",
    "--upgrade-module-path",
];

/// Other `java` and `jdb` options whose next argument is their value, so
/// isn't the main class.
const JVM_VALUE_OPTIONS: &[&str] = &[
    "--add-modules",
    "--add-exports",
    "--add-opens",
    "--add-reads",
    "--limit-modules",
    "--source",
    "--enable-native-access",
    "--describe-module",
    "-d",
    "-sourcepath",
    "-attach",
    "-listen",
];

/// Ruby's long options whose next argument, with no `=`, is their value.
const RUBY_VALUE_OPTIONS: &[&str] = &[
    "--encoding",
    "--external-encoding",
    "--internal-encoding",
    "--enable",
    "--disable",
    "--dump",
    "--backtrace-limit",
];

/// What a value is, where its meaning hangs on the option before it or the
/// variable holding it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Names {
    /// A JVM class or module path: entries relative to the folder the
    /// program starts in, an empty one that folder, `dir/*` the jars in
    /// `dir`.
    ClassPath,
    /// The JVM's native library folders, an empty entry the starting folder.
    LibraryPath,
    /// Ruby's `-I` and `RUBYLIB`: folders added to `$LOAD_PATH`, empty
    /// entries skipped.
    IncludePath,
    /// Ruby's `-r`: a library it looks up ([`ruby_require`]).
    Require,
}

/// A value found in a program's words: in word `word`, from byte `at` on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Reading {
    word: usize,
    at: usize,
    names: Names,
}

/// The path lists and library names in `words`, a program of `runtime`'s
/// arguments, or, `in_variable`, its options variable's words, in order.
/// The one parser anchoring, hashing and watching share.
fn readings(words: &[String], runtime: Runtime, in_variable: bool) -> Vec<Reading> {
    match runtime {
        Runtime::Jvm => jvm_readings(words, !in_variable),
        Runtime::Ruby => ruby_readings(words, in_variable),
        _ => Vec::new(),
    }
}

/// The JVM's class, module and library paths in `words`. On a
/// `command_line`, none past the main class, `-jar`'s jar or the main
/// module: those are the application's own arguments.
fn jvm_readings(words: &[String], command_line: bool) -> Vec<Reading> {
    let mut found = Vec::new();
    let mut reading = |word: usize, at: usize, names: Names| {
        found.push(Reading { word, at, names });
    };
    // `<module>=<path>`'s path starts past the `=`.
    let patched = |value: &str| value.find('=').map(|at| at + 1);
    let mut i = 0;
    while let Some(word) = words.get(i) {
        let next = words.get(i + 1);
        if JVM_LIST_OPTIONS.contains(&word.as_str()) {
            if next.is_some() {
                reading(i + 1, 0, Names::ClassPath);
            }
            i += 2;
            continue;
        }
        if word == "--patch-module" {
            if let Some(at) = next.and_then(|next| patched(next)) {
                reading(i + 1, at, Names::ClassPath);
            }
            i += 2;
            continue;
        }
        if let Some(option) = (JVM_CLASS_PATHS.iter()).find(|option| word.starts_with(**option)) {
            reading(i, option.len(), Names::ClassPath);
        } else if word.starts_with(JVM_LIBRARY_PATH) {
            reading(i, JVM_LIBRARY_PATH.len(), Names::LibraryPath);
        } else if let Some(rest) = word.strip_prefix("--patch-module=") {
            if let Some(at) = patched(rest) {
                reading(i, word.len() - rest.len() + at, Names::ClassPath);
            }
        } else if command_line {
            if matches!(word.as_str(), "-jar" | "-m" | "--module") || word.starts_with("--module=")
            {
                break;
            }
            if JVM_VALUE_OPTIONS.contains(&word.as_str()) {
                i += 2;
                continue;
            }
            if !word.starts_with('-') && !word.starts_with('@') {
                break;
            }
        }
        i += 1;
    }
    found
}

/// Ruby's `-I` lists and `-r` names in `words`, read as `ruby.c` reads its
/// switches: clustered (`-wrfoo`), the value attached or the next word. On
/// the command line, none past `--` or the script, whose arguments the rest
/// are; in `RUBYOPT` a word that's no value reads as switches with or
/// without its `-`.
fn ruby_readings(words: &[String], in_variable: bool) -> Vec<Reading> {
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(word) = words.get(i) {
        let mut next = i + 1;
        let switches = match word.strip_prefix('-') {
            Some(long) if long.starts_with('-') => {
                if long == "-" && !in_variable {
                    break;
                }
                if RUBY_VALUE_OPTIONS.contains(&word.as_str()) {
                    next += 1;
                }
                i = next;
                continue;
            }
            Some("") if !in_variable => break,
            Some(switches) => switches,
            None if in_variable => word,
            None => break,
        };
        let start = word.len() - switches.len();
        let bytes = switches.as_bytes();
        let mut at = 0;
        while let Some(&switch) = bytes.get(at) {
            at += 1;
            let attached = at < bytes.len();
            match switch {
                b'I' | b'r' => {
                    let names = match switch {
                        b'I' => Names::IncludePath,
                        _ => Names::Require,
                    };
                    if attached {
                        let at = start + at;
                        found.push(Reading { word: i, at, names });
                    } else if words.get(next).is_some() {
                        found.push(Reading {
                            word: next,
                            at: 0,
                            names,
                        });
                        next += 1;
                    }
                    break;
                }
                b'C' | b'X' | b'E' | b'e' => {
                    if !attached {
                        next += 1;
                    }
                    break;
                }
                // `-W:category` takes the rest; `-W2` a level.
                b'W' if bytes.get(at) == Some(&b':') => break,
                b'W' | b'T' | b'0' => {
                    while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                        at += 1;
                    }
                }
                // `-Ku`: one letter.
                b'K' => at += usize::from(attached && bytes[at].is_ascii()),
                b'a' | b'c' | b'd' | b'h' | b'l' | b'n' | b'p' | b's' | b'S' | b'U' | b'v'
                | b'w' | b'y' => {}
                _ => break,
            }
        }
        i = next;
    }
    found
}

/// The variables whose whole value is such a list.
fn list_variable(variable: &str) -> Option<Names> {
    match variable {
        "CLASSPATH" => Some(Names::ClassPath),
        "RUBYLIB" => Some(Names::IncludePath),
        _ => None,
    }
}

/// Each path list and library name of a program of `runtime` with the
/// arguments `args` and the environment `env`, as [`readings`] finds them:
/// with the variable holding it, if one does, and its value.
fn contextual<'a>(
    runtime: Runtime,
    args: &[String],
    env: &'a [(String, String)],
) -> Vec<(Option<&'a str>, Names, String)> {
    let values = |variable: Option<&'a str>, words: &[String], runtime| {
        (readings(words, runtime, variable.is_some()).into_iter())
            .map(|r| (variable, r.names, words[r.word][r.at..].to_owned()))
            .collect::<Vec<_>>()
    };
    let mut found = values(None, args, runtime);
    for (variable, value) in env {
        if let Some(names) = list_variable(variable) {
            found.push((Some(variable), names, value.clone()));
        } else if env_kind(variable) == EnvKind::Options {
            let words: Vec<String> = (option_words(value, quoting(variable)).into_iter())
                .map(|(word, _)| word)
                .collect();
            found.extend(values(
                Some(variable),
                &words,
                runtime_of_variable(variable),
            ));
        }
    }
    found
}

/// The entries of the path list `value`, a `names`.
fn list_entries(names: Names, value: &str) -> impl Iterator<Item = &str> {
    (value.split(LIST_SEPARATOR))
        .filter(move |entry| names != Names::IncludePath || !entry.is_empty())
}

/// Whether `name` is a path Ruby's `-r` reads from the folder it starts in,
/// without looking it up: `./x`, `../x`.
fn dot_relative(name: &str) -> bool {
    matches!(name, "." | "..") || name.starts_with("./") || name.starts_with("../")
}

/// Where in a spec a name stands, which says whether a relative one is the
/// extension's ([`anchored_name`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// An argument, or its option's value.
    Argument,
    /// A word of an options variable, or its option's value.
    Option,
    /// An entry of a [`PATH_VARIABLES`] list.
    Path,
    /// An entry of a preload list.
    Preload,
    /// An entry of any other variable.
    Other,
    /// An entry of a `names`, or a name Ruby's `-r` takes.
    Listed(Names),
}

/// What a name of a spec is to be instead, if anything else.
type Placing<'a> = &'a dyn Fn(Place, &str) -> Option<String>;

/// `value`, a `names`, each of its names as `place` has it.
fn placed_names(names: Names, value: &str, place: Placing) -> String {
    let placed = |name: &str| place(Place::Listed(names), name).unwrap_or_else(|| name.to_owned());
    if names == Names::Require {
        return placed(value);
    }
    let entries: Vec<String> = value.split(LIST_SEPARATOR).map(placed).collect();
    entries.join(&LIST_SEPARATOR.to_string())
}

/// `name`, where it stands in the spec of the extension installed in
/// `package`'s live directory, by absolute path there if it's the
/// extension's: what a program would read from the folder it starts in, as
/// `place` says, and an absolute path through another spelling of the
/// directory. What's there is looked up in the snapshot, so what's anchored
/// is what it holds.
fn anchored_name(package: &Package, place: Place, name: &str) -> Option<String> {
    let under = |path: &str| package.live.join(path).to_string_lossy().into_owned();
    // One path before a list, whose name may hold the separator.
    let one = match Path::new(name).is_relative() {
        true => inside(name, package).is_some(),
        false => read_at(package, name).exists(),
    };
    if matches!(place, Place::Argument | Place::Option)
        && !one
        && let Some(list) = anchored_list(name, package)
    {
        return Some(list);
    }
    if Path::new(name).is_absolute() {
        return respelled(package, name);
    }
    let ours = match place {
        Place::Argument => return inside(name, package),
        // `./x` or `../x` is the folder the program starts in's; a bare
        // `x/y` may be a package name (node's `--require @scope/pkg`), so
        // it's the extension's only if it's there. A switch (`-r./x`) isn't
        // a path to rewrite.
        Place::Option if name.starts_with('-') => false,
        Place::Option if dot_relative(name) => true,
        Place::Path if !name.starts_with('~') => true,
        Place::Preload if relative_path(name) => true,
        Place::Option | Place::Path | Place::Preload | Place::Other => {
            return inside(name, package);
        }
        Place::Listed(Names::Require) => dot_relative(name),
        // Skipped, and expanded, by Ruby.
        Place::Listed(Names::IncludePath) => !name.is_empty() && !name.starts_with('~'),
        // The JVM reads an empty entry as the starting folder, and `~` as a
        // folder's name.
        Place::Listed(Names::ClassPath | Names::LibraryPath) => {
            if name.is_empty() {
                return Some(package.live.to_string_lossy().into_owned());
            }
            true
        }
    };
    ours.then(|| under(name))
}

/// The absolute `name` by its path under `package`'s live directory, if it's
/// another spelling of one there.
fn respelled(package: &Package, name: &str) -> Option<String> {
    if Path::new(name).is_relative() || Path::new(name).starts_with(package.live) {
        return None;
    }
    let spelled = spelling_in_package(package.live, package.snapshot, name)?;
    (stays_inside(&spelled)).then(|| under(package.live, spelled).to_string_lossy().into_owned())
}

/// `path` with a leading `~` made the home folder the program sees: `HOME`
/// as `env` sets it, else this process's. `None` for another user's, or
/// with no home to be had: where it leads isn't known, so what reads it is
/// unverifiable.
fn expand_home(path: &str, env: &[(String, String)]) -> Option<PathBuf> {
    let Some(rest) = path.strip_prefix('~') else {
        return Some(PathBuf::from(path));
    };
    if !(rest.is_empty() || rest.starts_with('/')) {
        return None;
    }
    let home = (env.iter().rev())
        .find(|(name, _)| name == "HOME")
        .map(|(_, home)| PathBuf::from(home))
        .or_else(std::env::home_dir)?;
    Some(home.join(rest.trim_start_matches('/')))
}

/// Ruby's `$LOAD_PATH` as far as the invocation sets it, each folder where
/// `package`'s is read ([`read_at`]): the command line's `-I`, then `RUBYOPT`'s, then
/// `RUBYLIB`'s. Ruby's own folders and its gems' follow, which aren't known
/// without running it.
fn ruby_load_path(
    found: &[(Option<&str>, Names, String)],
    env: &[(String, String)],
    package: &Package,
) -> Vec<PathBuf> {
    let mut includes: Vec<_> = (found.iter())
        .filter(|(_, names, _)| *names == Names::IncludePath)
        .collect();
    includes.sort_by_key(|(variable, ..)| match variable {
        None => 0,
        Some("RUBYLIB") => 2,
        Some(_) => 1,
    });
    (includes.into_iter())
        .flat_map(|(_, names, value)| list_entries(*names, value))
        .filter_map(|entry| expand_home(entry, env))
        .map(|folder| read_at(package, &folder.to_string_lossy()))
        .collect()
}

/// The suffix of a native library Ruby loads.
const RUBY_NATIVE: &str = if cfg!(target_os = "macos") {
    "bundle"
} else {
    "so"
};

/// The file names `require name` looks for, in order (`load.c`'s
/// `search_required`): a `.rb` name as it is; a `.so`, `.o` or native one
/// as the platform's native library; else with `.rb`, then the native
/// suffix.
fn ruby_features(name: &str) -> Vec<String> {
    let suffix = (name.rsplit_once('.')).filter(|(_, suffix)| !suffix.contains('/'));
    match suffix {
        Some((_, "rb")) => vec![name.to_owned()],
        Some((stem, suffix)) if matches!(suffix, "so" | "o") || suffix == RUBY_NATIVE => {
            vec![format!("{stem}.{RUBY_NATIVE}")]
        }
        _ => vec![
            format!("{name}{}", verbatim!(".rb")),
            format!("{name}.{RUBY_NATIVE}"),
        ],
    }
}

/// What Ruby's lookup finds for a `-r` name.
#[derive(Debug, PartialEq)]
enum Required {
    File(PathBuf),
    /// A native library found for a name that doesn't say it is one: Ruby
    /// tries `.rb` through all of `$LOAD_PATH` first, its own folders and
    /// its gems' too, so what it loads isn't known.
    Native(PathBuf),
    /// Nothing the invocation's folders hold: Ruby's own library or a gem's,
    /// or nothing at all.
    Unresolved,
    /// A folder on the way can't be looked into, or a `~` name's home isn't
    /// known.
    Unreadable(PathBuf),
}

/// Whether Ruby reads the `-r` name `name` as a path, not looking it up in
/// `$LOAD_PATH`.
fn is_direct(name: &str) -> bool {
    Path::new(name).is_absolute() || name.starts_with('~') || dot_relative(name)
}

/// Where `ruby -r name` looks, in order, with `load` as `$LOAD_PATH`
/// ([`ruby_load_path`]): an absolute, `~` or `./` name as that path, where
/// it's read ([`read_at`]); else in each folder of `load`, each suffix
/// ([`ruby_features`]) through all of them before the next, as
/// `rb_find_file_ext` does. `None` for a `~` whose home isn't known.
fn ruby_candidates(
    name: &str,
    load: &[PathBuf],
    env: &[(String, String)],
    package: &Package,
) -> Option<Vec<PathBuf>> {
    if name.is_empty() {
        return Some(Vec::new());
    }
    let mut candidates = Vec::new();
    for feature in ruby_features(name) {
        match is_direct(name) {
            true => {
                let path = expand_home(&feature, env)?;
                candidates.push(read_at(package, &path.to_string_lossy()));
            }
            false => candidates.extend(load.iter().map(|folder| folder.join(&feature))),
        }
    }
    Some(candidates)
}

/// The file `ruby -r name` loads: the first of [`ruby_candidates`] there.
fn ruby_require(
    name: &str,
    load: &[PathBuf],
    env: &[(String, String)],
    package: &Package,
) -> Required {
    let Some(candidates) = ruby_candidates(name, load, env, package) else {
        return Required::Unreadable(PathBuf::from(name));
    };
    // Only the invocation's folders were searched for the `.rb` that would
    // come before it.
    let looked_up = !is_direct(name) && ruby_features(name).len() > 1;
    for candidate in candidates {
        match fs::metadata(&candidate) {
            Ok(meta) if !meta.is_dir() => {
                let native = candidate.extension().is_some_and(|ext| ext == RUBY_NATIVE);
                return match looked_up && native {
                    true => Required::Native(candidate),
                    false => Required::File(candidate),
                };
            }
            Ok(_) => {}
            Err(error) if absent(&error) => {}
            Err(_) => return Required::Unreadable(candidate),
        }
    }
    Required::Unresolved
}

/// The most paths outside an extension watched for one adapter: one reading
/// more can't be watched whole, so can't be allowed.
const WATCHED_OUTSIDE: usize = 10_000;

/// What `spec`, of the extension in `package`, reads outside it through its class paths and `-r` names ([`contextual`]), for
/// kiln, which watches only the extension's own files: each class path entry,
/// a folder with all under it, `dir/*` with its jars, and each place a `-r`
/// name is looked for up to where it's found, there or not. With whether
/// that's all of them, or only the first [`WATCHED_OUTSIDE`].
fn outside_files(spec: &AdapterSpec, package: &Package) -> (Vec<PathBuf>, bool) {
    let dir = package.snapshot;
    let outside = |path: &Path| match dunce::canonicalize(path) {
        Ok(path) => !path.starts_with(dir),
        Err(_) => !path.starts_with(dir),
    };
    let values = contextual(runtime_of_command(&spec.command), &spec.args, &spec.env);
    let load = ruby_load_path(&values, &spec.env, package);
    let mut files = Vec::new();
    for (_, names, value) in &values {
        match names {
            Names::ClassPath => {
                for entry in list_entries(*names, value) {
                    let folder = without_wildcard(entry);
                    let path = read_at(package, folder);
                    if !outside(&path) {
                        continue;
                    }
                    files.push(path.clone());
                    if folder == entry {
                        files_under(&path, &mut files);
                    } else if let Ok(jars) = jars(&path) {
                        files.extend(jars.into_iter().map(|jar| path.join(jar)));
                    }
                }
            }
            Names::Require => {
                for candidate in
                    (ruby_candidates(value, &load, &spec.env, package).into_iter()).flatten()
                {
                    let found = candidate.is_file();
                    if outside(&candidate) {
                        files.push(candidate);
                    }
                    if found {
                        break;
                    }
                }
            }
            Names::LibraryPath | Names::IncludePath => {}
        }
    }
    let whole = files.len() <= WATCHED_OUTSIDE;
    files.truncate(WATCHED_OUTSIDE);
    (files, whole)
}

/// Adds everything under the folder `root`, if it's one, to `files`, links
/// followed, each folder once, until there are more than
/// [`WATCHED_OUTSIDE`].
fn files_under(root: &Path, files: &mut Vec<PathBuf>) {
    let mut seen = HashSet::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        if !dunce::canonicalize(&folder).is_ok_and(|folder| seen.insert(folder)) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if files.len() > WATCHED_OUTSIDE {
                return;
            }
            let path = entry.path();
            files.push(path.clone());
            if path.is_dir() {
                folders.push(path);
            }
        }
    }
}

/// Whether `path` leads to a FIFO, which a read of would wait on.
fn is_fifo(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt as _;
        fs::metadata(path).is_ok_and(|meta| meta.file_type().is_fifo())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// Whether `error` says nothing is there.
fn absent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// The package in `dir`, read where it's installed.
fn live_package(dir: &Path) -> Package<'_> {
    Package {
        live: dir,
        snapshot: dir,
        recorded: None,
    }
}

/// The files and folders the path lists and library names of an invocation
/// of the extension in `dir` lead to, for [`adapter_files`] to watch: each
/// entry, an empty one the folder itself, and each file a `-r` name loads,
/// under `dir` by its path from it.
fn contextual_files(
    runtime: Runtime,
    args: &[String],
    env: &[(String, String)],
    dir: &Path,
) -> Vec<PathBuf> {
    let found = contextual(runtime, args, env);
    let package = &live_package(dir);
    let load = ruby_load_path(&found, env, package);
    let mut files = Vec::new();
    for (_, names, value) in &found {
        if *names == Names::Require {
            // One outside the extension isn't kiln's to watch: each launch
            // reads it again.
            if let Required::File(file) | Required::Native(file) =
                ruby_require(value, &load, env, package)
                && let Ok(file) = file.strip_prefix(dir)
            {
                files.push(file.to_owned());
            }
            continue;
        }
        files.extend(list_entries(*names, value).map(|entry| match entry {
            "" => PathBuf::from("."),
            entry => PathBuf::from(entry),
        }));
    }
    files
}

/// The names of the jars `dir/*` stands for in `folder`, as the JVM expands
/// it: each ending `.jar` or `.JAR`, sorted.
fn jars(folder: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    let mut jars = Vec::new();
    for entry in fs::read_dir(folder)? {
        let name = entry?.file_name();
        let suffix = Path::new(&name).extension();
        if suffix.is_some_and(|suffix| suffix == "jar" || suffix == "JAR") {
            jars.push(name);
        }
    }
    jars.sort();
    Ok(jars)
}

/// A word, an option or an argument of a program of `runtime`, split
/// around the name of a file it may hold: before, the name, after, as that
/// program reads it:
/// - the JVM: a file option's path ([`JVM_FILE_OPTIONS`], before the
///   agent's own `=options`), an `@argfile`'s file, and a file property's
///   value past an override `=` and a `file:` ([`JVM_FILE_PROPERTIES`]);
/// - Perl: an attached `-I<dir>` (Ruby's, and the JVM's path lists, are
///   [`readings`]');
/// - any: a `--flag=value`'s value; else the whole word.
fn word_parts(word: &str, runtime: Runtime) -> (&str, &str, &str) {
    if runtime == Runtime::Jvm {
        for option in JVM_FILE_OPTIONS {
            if let Some(rest) = word.strip_prefix(option) {
                let end = rest.find('=').unwrap_or(rest.len());
                let (name, after) = rest.split_at(end);
                return (&word[..option.len()], name, after);
            }
        }
        if word.starts_with('@') {
            return word_split(word, 1);
        }
        for property in JVM_FILE_PROPERTIES {
            if let Some(rest) = word
                .strip_prefix(property)
                .and_then(|rest| rest.strip_prefix('='))
            {
                let rest = rest.strip_prefix('=').unwrap_or(rest);
                let rest = rest.strip_prefix("file:").unwrap_or(rest);
                return word_split(word, word.len() - rest.len());
            }
        }
    }
    if runtime == Runtime::Perl && word.len() > 2 && word.starts_with("-I") {
        return word_split(word, 2);
    }
    let (flag, name) = word_name(word);
    (flag, name, "")
}

/// `word` split at byte `at` into what's before and the name.
fn word_split(word: &str, at: usize) -> (&str, &str, &str) {
    let (before, name) = word.split_at(at);
    (before, name, "")
}

/// Every name `words`, a program of `runtime`'s arguments or options in
/// order, may hold for a file: each word and its name ([`word_parts`]).
/// The entries of its path lists are [`readings`]'.
fn file_names(words: &[String], runtime: Runtime) -> Vec<String> {
    let mut names = Vec::new();
    for word in words {
        names.push(word.clone());
        let (before, name, _) = word_parts(word, runtime);
        if !before.is_empty() {
            names.push(name.to_owned());
        }
    }
    names.retain(|name| !name.is_empty());
    names
}

/// A name a file in `name`'s folder takes the place of: a class path's
/// `lib/*` stands for the jars in `lib`.
fn without_wildcard(name: &str) -> &str {
    match name.strip_suffix("/*") {
        Some(folder) => folder,
        None if name == "*" => ".",
        None => name,
    }
}

/// Every name `value`, the value of the environment variable `variable`,
/// holds, decoded, as the program reading the variable reads it: a preload
/// list split at colons and white space alike, an options variable word by
/// word as its reader decodes quotes ([`option_words`], a `--flag=value`'s
/// value on its own), and any other at the path list separator, each entry
/// whole, spaces and all. The one reading anchoring ([`placed_value`]),
/// hashing and watching share, so they can't disagree about which files a
/// value names.
fn env_names(variable: &str, value: &str) -> Vec<String> {
    match env_kind(variable) {
        EnvKind::Options => {
            let words: Vec<String> = (option_words(value, quoting(variable)).into_iter())
                .map(|(word, _)| word)
                .collect();
            file_names(&words, runtime_of_variable(variable))
        }
        kind => {
            let mut names: Vec<String> = (split_names(kind, value).into_iter())
                .map(|range| value[range].to_owned())
                .collect();
            // As dyld reads it too: a path holding a space, whole.
            if variable == "DYLD_INSERT_LIBRARIES" {
                let entries = split_names(EnvKind::ColonPreload, value).into_iter();
                names.extend(entries.map(|range| value[range].to_owned()));
                names.sort();
                names.dedup();
            }
            names
        }
    }
}

/// What a folder holds, entry by entry: a regular file inside the
/// extension, by its canonical path; a symlink to a folder inside it, by
/// where it leads (listed always, its files once); a symlink leading out
/// of it, or to nothing, by where it leads; anything else that isn't a
/// folder (a FIFO, a socket, a device), never opened; and what can't be
/// listed or looked at.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum TreeFile {
    Inside(PathBuf),
    Alias(PathBuf),
    Outside(PathBuf),
    Dangling(PathBuf),
    Special(PathBuf),
    Unreadable,
}

/// Each entry under the canonical directory `root`, inside the canonical
/// extension directory `dir`, by its path under `root`, sorted
/// ([`TreeFile`]). A symlink to a folder inside `dir` is listed, and its
/// folder's entries the first time it's reached, so a loop ends and a link
/// to a folder already reached still counts, as a link. A folder that
/// can't be listed, or an entry that can't be looked at, is listed as
/// [`TreeFile::Unreadable`], never left out.
fn tree_files(root: &Path, dir: &Path) -> Vec<(PathBuf, TreeFile)> {
    let mut files = Vec::new();
    let mut seen = HashSet::from([root.to_owned()]);
    // Breadth first, by name, so the listing doesn't hang on the order
    // the file system gives.
    let mut queue = std::collections::VecDeque::from([PathBuf::new()]);
    while let Some(folder) = queue.pop_front() {
        let Ok(entries) = fs::read_dir(root.join(&folder)) else {
            files.push((folder, TreeFile::Unreadable));
            continue;
        };
        let mut listed = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => listed.push(entry),
                Err(_) => files.push((folder.clone(), TreeFile::Unreadable)),
            }
        }
        listed.sort_by_key(fs::DirEntry::file_name);
        for entry in listed {
            let name = folder.join(entry.file_name());
            let Ok(kind) = entry.file_type() else {
                files.push((name, TreeFile::Unreadable));
                continue;
            };
            let target = match dunce::canonicalize(entry.path()) {
                Ok(target) => target,
                Err(_) => {
                    let file = match fs::read_link(entry.path()) {
                        Ok(target) if kind.is_symlink() => TreeFile::Dangling(target),
                        _ => TreeFile::Unreadable,
                    };
                    files.push((name, file));
                    continue;
                }
            };
            let Ok(meta) = fs::metadata(&target) else {
                files.push((name, TreeFile::Unreadable));
                continue;
            };
            if !target.starts_with(dir) {
                files.push((name, TreeFile::Outside(target)));
            } else if meta.is_dir() {
                if kind.is_symlink() {
                    files.push((name.clone(), TreeFile::Alias(target.clone())));
                }
                if seen.insert(target) {
                    queue.push_back(name);
                }
            } else if meta.is_file() {
                files.push((name, TreeFile::Inside(target)));
            } else {
                files.push((name, TreeFile::Special(target)));
            }
        }
    }
    files.sort();
    files
}

/// What a Ruby `-r` name's hash says, after [`UNVERIFIABLE`], when no folder
/// the invocation gives holds it: Ruby looks further, in its own folders and
/// its gems', and what it loads there isn't known, so can't be consented to.
pub(crate) const UNRESOLVED_NAME: &str = "unresolved-name";

/// What a class path entry's hash starts with when nothing is there yet.
const MISSING: &str = "missing";

/// A [`Invocation::script_hashes`] value: the hash, or the mark standing for
/// one, then what it's of.
fn marked(mark: &str, what: &str) -> String {
    format!("{mark}{}{what}", verbatim!(" "))
}

/// The hash of an input that can't be read or verified. An invocation
/// with one ([`verifiable`]) can't be granted, is never taken as granted
/// whatever a stored decision says, and is refused at every check, so
/// nothing rests on this comparing unequal to itself, in this session or a
/// later one.
const UNVERIFIABLE: &str = "unverifiable";

fn unverifiable() -> String {
    UNVERIFIABLE.to_owned()
}

/// Whether everything `invocation` runs could be read: the whole package
/// and each input it names.
pub(crate) fn verifiable(invocation: &Invocation) -> bool {
    invocation.package_hash != PACKAGE_INCOMPLETE
        && !(invocation.script_hashes.values()).any(|hash| hash.starts_with(UNVERIFIABLE))
}

/// The files and folders `invocation` names whose contents were hashed, by
/// canonical path: not the marks standing for a hash, nor the links along
/// the way.
pub(crate) fn hashed_files(invocation: &Invocation) -> impl Iterator<Item = &str> {
    (invocation.script_hashes.values()).filter_map(|hashed| {
        let (hash, path) = hashed.split_once(' ')?;
        // A SHA-256 in hex.
        let digest = hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
        digest.then_some(path)
    })
}

/// Each symlink resolving `name` from `dir` passes through, with what it
/// reads ([`symlinks_along`]), written out for a hash: every mapping on the
/// way, not only where it ends.
fn chain_text(links: &[(PathBuf, PathBuf)]) -> String {
    (links.iter())
        .map(|(link, target)| format!("{} => {}", link.display(), target.display()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `path`, if it's in `package`'s snapshot, where that is installed.
fn installed(package: &Package, path: &Path) -> PathBuf {
    match path.strip_prefix(package.snapshot) {
        Ok(rel) => under(package.live, rel),
        Err(_) => path.to_owned(),
    }
}

/// Where `name`, of `package`, is read: in the snapshot if it's the
/// package's, as a launch is given it ([`bound`]).
fn read_at(package: &Package, name: &str) -> PathBuf {
    match Path::new(name).is_absolute() {
        true => package.rebase(name, Named::FlagValue),
        false => None,
    }
    .unwrap_or_else(|| package.snapshot.join(name))
}

/// [`kiln::extensions::symlinks_along`], each link in `package`'s snapshot by
/// where it's installed.
fn symlinks_along(package: &Package, root: &Path, name: &Path) -> Links {
    (kiln::extensions::symlinks_along(root, name).into_iter())
        .map(|(link, target)| (installed(package, &link), target))
        .collect()
}

/// The hash of each entry under the canonical directory `root` (inside
/// `package`'s snapshot), with its path under `root`, in one SHA-256, and the links it went through ([`Links`]): a regular file by its
/// contents, and, reached through links, by every mapping resolving it
/// passes through and the canonical file they end at; a symlink, to a
/// folder inside or out, or to nothing, by every such mapping too; and
/// anything that can't be read or isn't a regular file or folder,
/// [`unverifiable`]. So a file added, removed, renamed or changed under it
/// is a change, through a symlinked folder too, and so is any link on the
/// way pointed elsewhere, even at an identical file.
fn tree_hash_links(root: &Path, package: &Package) -> (String, Links) {
    let mut hasher = Sha256::new();
    let mut links = Links::new();
    let mut verified = true;
    let chain_to = |name: &Path| symlinks_along(package, root, name);
    for (name, file) in tree_files(root, package.snapshot) {
        hasher.update(name.as_os_str().as_encoded_bytes());
        hasher.update([0]);
        match &file {
            TreeFile::Inside(path) => {
                let hash = file_hash(path);
                verified &= hash.is_some();
                hasher.update(hash.unwrap_or_default().as_bytes());
                let chain = chain_to(&name);
                if !chain.is_empty() {
                    hasher.update(b"=> ");
                    hasher.update(installed(package, path).as_os_str().as_encoded_bytes());
                    hasher.update([0]);
                    hasher.update(chain_text(&chain).as_bytes());
                    links.extend(chain);
                }
            }
            TreeFile::Alias(target) | TreeFile::Outside(target) | TreeFile::Dangling(target) => {
                let chain = chain_to(&name);
                hasher.update(b"=> ");
                hasher.update(installed(package, target).as_os_str().as_encoded_bytes());
                hasher.update(chain_text(&chain).as_bytes());
                links.extend(chain);
            }
            TreeFile::Special(_) | TreeFile::Unreadable => verified = false,
        }
        hasher.update([0]);
    }
    let hash = match verified {
        true => format!("{:x}", hasher.finalize()),
        // Not hidden in a digest, so it's seen for what it is.
        false => unverifiable(),
    };
    (hash, links)
}

/// The SHA-256 of the regular file at `path`, in hex: `None` for anything
/// else (a FIFO, a socket, a device), which is never opened, or a file that
/// can't be read. A file swapped for a FIFO meanwhile isn't waited on
/// either ([`hash_file`]).
fn file_hash(path: &Path) -> Option<String> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    hash_file(path)
}

/// `name` by absolute path under `package`'s live directory, if it's relative
/// and its snapshot has something inside it by that name.
fn inside(name: &str, package: &Package) -> Option<String> {
    let path = Path::new(name);
    if name.is_empty() || !path.is_relative() || name.starts_with('~') {
        return None;
    }
    let canonical = dunce::canonicalize(package.snapshot.join(path)).ok()?;
    (canonical.starts_with(package.snapshot))
        .then(|| package.live.join(path).to_string_lossy().into_owned())
}

/// `list`, the list in an argument or an option's value of any program, with
/// each relative entry by absolute path under `package`'s live directory, and
/// each absolute one there by its path there, if some entry is in the package,
/// so it's a path list of the extension's. One not there yet counts too, as it
/// would otherwise be read from the folder the program starts in: every
/// relative entry is, an empty one as the directory itself, a number
/// (`main.c:12`) or one under `~` too. The first entry may
/// follow a `key=`, or a switch: a long one's `:` (`-Xbootclasspath/a:x`), or
/// a one-letter one's letter (`-Ix:y`), there or not.
fn anchored_list(list: &str, package: &Package) -> Option<String> {
    let entries: Vec<&str> = list.split(LIST_SEPARATOR).collect();
    let [first, rest @ ..] = &entries[..] else {
        return None;
    };
    if rest.is_empty() {
        return None;
    }
    let absolute = |entry: &str| match Path::new(entry).starts_with(package.live) {
        true => Some(entry.to_owned()),
        false => respelled(package, entry),
    };
    let ours = |entry: &str| match Path::new(entry).is_absolute() {
        true => absolute(entry).is_some(),
        false => inside(without_wildcard(entry), package).is_some(),
    };
    let anchor = |entry: &str| {
        if Path::new(entry).is_absolute() {
            return absolute(entry).unwrap_or_else(|| entry.to_owned());
        }
        // Every one: an empty one may be the folder the program starts in,
        // and `~` or a number may name a folder there.
        match entry.is_empty() {
            true => package.live.to_string_lossy().into_owned(),
            false => package.live.join(entry).to_string_lossy().into_owned(),
        }
    };
    // Where the first entry's path starts, if it holds one: past a `key=`;
    // past a one-letter switch (`-I<path>`); none if it's a long switch
    // whose list starts after its `:` (`-Xbootclasspath/a:`, `--opt:`).
    let keyed = first.find('=').map(|at| at + 1);
    let start = match first.strip_prefix('-') {
        _ if ours(first) => Some(0),
        Some(_) if keyed.is_some() => keyed,
        Some(switch) if switch.starts_with(['-', 'X']) => None,
        Some(switch) => (switch.chars().next())
            .map(|letter| 1 + letter.len_utf8())
            .filter(|at| *at < first.len()),
        None => keyed.or(Some(0)),
    };
    let first_ours = start.is_some_and(|at| ours(&first[at..]));
    if !first_ours && !rest.iter().any(|entry| ours(entry)) {
        return None;
    }
    let first = match start {
        Some(at) => format!("{}{}", &first[..at], anchor(&first[at..])),
        None => (*first).to_owned(),
    };
    let words: Vec<String> = std::iter::once(first)
        .chain(rest.iter().map(|entry| anchor(entry)))
        .collect();
    Some(words.join(&LIST_SEPARATOR.to_string()))
}

/// Whether `name` is a path relative to the folder a program starts in:
/// not absolute, not under `~`, and holding a `/`.
fn relative_path(name: &str) -> bool {
    let has_separator = name.contains('/') || (cfg!(windows) && name.contains('\\'));
    has_separator && Path::new(name).is_relative() && !name.starts_with('~')
}

/// `value`, of the environment variable `variable`, with each name in it
/// ([`env_names`], an options variable's path lists and library names as
/// [`readings`] finds them) as `place` has it. The separators, and an options
/// variable's words that don't change, are kept as they were written.
fn placed_value(variable: &str, value: &str, place: Placing) -> String {
    if let Some(names) = list_variable(variable) {
        return placed_names(names, value, place);
    }
    let kind = env_kind(variable);
    if kind == EnvKind::Options {
        let quoting = quoting(variable);
        let mut out = value.to_owned();
        let runtime = runtime_of_variable(variable);
        let (words, ranges): (Vec<String>, Vec<_>) =
            option_words(value, quoting).into_iter().unzip();
        let found = readings(&words, runtime, true);
        for (i, (word, range)) in words.iter().zip(ranges).enumerate().rev() {
            let placed = match found.iter().find(|reading| reading.word == i) {
                Some(reading) => {
                    let (before, listed) = word.split_at(reading.at);
                    format!("{before}{}", placed_names(reading.names, listed, place))
                }
                None => {
                    let (before, name, after) = word_parts(word, runtime);
                    match place(Place::Option, name) {
                        Some(name) => format!("{before}{name}{after}"),
                        None => continue,
                    }
                }
            };
            if placed != *word {
                out.replace_range(range, &encode_word(&placed, quoting));
            }
        }
        return out;
    }
    let at = match kind {
        EnvKind::PathList => Place::Path,
        EnvKind::Preload | EnvKind::ColonPreload => Place::Preload,
        EnvKind::Options | EnvKind::Other => Place::Other,
    };
    let mut out = value.to_owned();
    for range in split_names(kind, value).into_iter().rev() {
        if let Some(name) = place(at, &value[range.clone()]) {
            out.replace_range(range, &name);
        }
    }
    out
}

/// `spec`'s arguments and environment with each name in them as `place` has
/// it: an argument whole, or its option's value; its arguments' path lists and
/// library names; and the names its environment holds ([`placed_value`]).
/// Its command is the caller's. The one walk anchoring and binding share.
fn placed(mut spec: AdapterSpec, place: Placing) -> AdapterSpec {
    let runtime = runtime_of_command(&spec.command);
    let found = readings(&spec.args, runtime, false);
    for (i, arg) in spec.args.iter_mut().enumerate() {
        if let Some(reading) = found.iter().find(|reading| reading.word == i) {
            let (before, listed) = arg.split_at(reading.at);
            *arg = format!("{before}{}", placed_names(reading.names, listed, place));
            continue;
        }
        // As its option's value, then whole.
        let (before, name, after) = word_parts(arg, runtime);
        if !before.is_empty()
            && let Some(name) = place(Place::Argument, name)
        {
            *arg = format!("{before}{name}{after}");
        } else if let Some(name) = place(Place::Argument, arg) {
            *arg = name;
        }
    }
    for (variable, value) in &mut spec.env {
        *value = placed_value(variable, value, place);
    }
    spec
}

/// `spec`, of the extension in `package`, with what it names inside it by
/// absolute path under its live directory ([`anchored_name`]), so the adapter
/// reads the very files consent hashed whatever folder it starts in: a
/// relative command with a `/`, and what its arguments and environment name
/// ([`placed`]). The rest is as written. Reads the snapshot.
fn anchored(mut spec: AdapterSpec, package: &Package) -> AdapterSpec {
    spec.command = in_extension(&spec.command, package.live);
    if let Some(command) = (spec.command.to_str()).and_then(|name| respelled(package, name)) {
        spec.command = command.into();
    }
    placed(spec, &|place, name| anchored_name(package, place, name))
}

/// `spec`, [`anchored`] in `package`, with what it names there rebased onto
/// its snapshot ([`Package::rebase_text`]): what a launch runs. With whether
/// that's all of it: nothing it names leads to the live directory, or out of
/// the snapshot.
fn bound(mut spec: AdapterSpec, package: &Package) -> (AdapterSpec, bool) {
    let whole = std::cell::Cell::new(true);
    let live = package.live.to_string_lossy();
    let bind = |place: Place, name: &str| {
        let named = match place {
            Place::Argument => Named::Argument,
            _ => Named::FlagValue,
        };
        // Any relative name left isn't the extension's.
        let listed = name.contains(LIST_SEPARATOR) && name.contains(&*live);
        if !Path::new(name).is_absolute() && !listed {
            return None;
        }
        let mut leads = std::iter::once(name).chain(name.split(LIST_SEPARATOR));
        if package.text_unbound(name, named) || leads.any(|path| leads_to(path, package.live)) {
            whole.set(false);
        }
        package.rebase_text(name, named)
    };
    if let Some(command) = bind(Place::Other, &spec.command.to_string_lossy()) {
        spec.command = command.into();
    }
    let spec = placed(spec, &bind);
    let texts = std::iter::once(spec.command.to_string_lossy().into_owned())
        .chain(spec.args.iter().cloned())
        .chain(spec.env.iter().flat_map(|(variable, value)| {
            let words = option_words(value, quoting(variable));
            let words = words.into_iter().map(|(word, _)| word);
            std::iter::once(value.clone()).chain(words)
        }));
    let whole = whole.get() && !texts.into_iter().any(|text| names_folder(&text, &live));
    (spec, whole)
}

/// Whether the absolute path `name`, not itself under the canonical directory
/// `live`, leads there through links, whether or not what it names is there.
fn leads_to(name: &str, live: &Path) -> bool {
    let path = Path::new(name);
    path.is_absolute()
        && !path.starts_with(live)
        && resolve(Path::new(""), path).is_some_and(|(end, _)| end.starts_with(live))
}

/// Whether `text` names the folder `folder`, or something in it, anywhere.
fn names_folder(text: &str, folder: &str) -> bool {
    text.match_indices(folder).any(|(at, _)| {
        let next = text[at + folder.len()..].chars().next();
        !next.is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
    })
}

/// Every symlink a hash went through, with what it read: each resolving a
/// name an argument or the environment holds, or the command, and each
/// under a folder hashed, every one on the way
/// ([`symlinks_along`]), one in the package by where it's installed. Cheap to
/// look at again ([`links_moved`]), so a link pointed elsewhere is seen
/// without hashing anything again.
type Links = Vec<(PathBuf, PathBuf)>;

/// Whether any of `links` no longer reads what it did.
fn links_moved(links: &Links) -> bool {
    (links.iter()).any(|(link, read)| fs::read_link(link).ok().as_ref() != Some(read))
}

/// The hash of each file or directory of `package` that `spec`, [`anchored`]
/// in it and its program found, names: its program, what an argument names,
/// and what a name its environment holds names ([`env_names`]), keyed
/// `$NAME=name`, and of what else it leads to outside; with the [`Links`] they
/// were reached through. Read in the snapshot, and written as installed.
///
/// Fails closed: an input that exists but can't be read or verified (an
/// unreadable file or folder, a FIFO or other special file; outside the
/// extension, a program that isn't a regular file, or a FIFO named) is hashed
/// [`unverifiable`], so the invocation is never the one granted while it
/// lasts. Files are read only by [`file_hash`], which never waits on one.
/// Reads those files, so call it off the main thread.
fn hashes_and_links(spec: &AdapterSpec, package: &Package) -> (BTreeMap<String, String>, Links) {
    let dir = package.snapshot;
    let mut hashes = BTreeMap::new();
    let links = std::cell::RefCell::new(Links::new());
    let chains = std::cell::RefCell::new(BTreeMap::<String, String>::new());
    let shown = |path: &Path| installed(package, path).display().to_string();
    // Every mapping resolving `name` goes through, in the hash and the
    // links, whatever it ends at.
    let follow = |key: &str, name: &str| {
        let chain = symlinks_along(package, dir, &read_at(package, name));
        if !chain.is_empty() {
            chains
                .borrow_mut()
                .insert(format!("links {key}"), chain_text(&chain));
            links.borrow_mut().extend(chain);
        }
    };
    follow("command", &spec.command.to_string_lossy());
    // What's at `name` inside the extension; outside it, only a FIFO,
    // which nothing can read as it was consented to.
    let read = |name: &str| -> Option<String> {
        let path = dunce::canonicalize(read_at(package, name)).ok()?;
        if !path.starts_with(dir) {
            return is_fifo(&path).then(|| format!("{} {}", unverifiable(), path.display()));
        }
        let Ok(meta) = fs::metadata(&path) else {
            return Some(format!("{} {}", unverifiable(), shown(&path)));
        };
        let hash = if meta.is_dir() {
            let (hash, aliases) = tree_hash_links(&path, package);
            links.borrow_mut().extend(aliases);
            hash
        } else {
            // A regular file by its contents; anything else, or one that
            // can't be read, matches nothing.
            file_hash(&path).unwrap_or_else(unverifiable)
        };
        Some(format!("{hash} {}", shown(&path)))
    };
    let hashed = |name: &str| -> Option<String> {
        let name = without_wildcard(name);
        follow(name, name);
        read(name)
    };
    // The program, its chain followed above: outside the extension it isn't
    // read, but what isn't a regular file is no program.
    if spec.command.is_absolute() {
        let path = spec.command.to_string_lossy().into_owned();
        let special = fs::metadata(read_at(package, &path)).is_ok_and(|meta| !meta.is_file());
        let hash = match special {
            true => Some(format!("{} {path}", unverifiable())),
            false => read(&path),
        };
        if let Some(hash) = hash {
            hashes.insert(path, hash);
        }
    }
    // As each argument reads for the program it's given to.
    let runtime = runtime_of_command(&spec.command);
    for name in arg_names(&spec.args, runtime) {
        if let Some(hash) = hashed(&name) {
            hashes.insert(name, hash);
        }
    }
    for (variable, value) in &spec.env {
        for name in env_names(variable, value) {
            if let Some(hash) = hashed(&name) {
                hashes.insert(format!("${variable}={name}"), hash);
            }
        }
    }
    // A class path entry or a required file, wherever it is: inside the
    // extension as any name is, outside by what's there.
    let entry_hash = |name: &str| -> String {
        if let Some(hash) = hashed(name) {
            return hash;
        }
        let path = match dunce::canonicalize(read_at(package, name)) {
            Ok(path) => path,
            Err(error) if absent(&error) => return marked(MISSING, name),
            Err(_) => return marked(UNVERIFIABLE, name),
        };
        let hash = match fs::metadata(&path) {
            // Bounded, as a package's is, every link followed.
            Ok(meta) if meta.is_dir() => Some(workspace_tree_hash(&path, "", &|_| true))
                .filter(|hash| hash != PACKAGE_INCOMPLETE),
            Ok(_) => file_hash(&path),
            Err(_) => None,
        };
        format!("{} {}", hash.unwrap_or_else(unverifiable), shown(&path))
    };
    // `dir/*`: each jar in `dir`, by name and content.
    let wildcard_hash = |entry: &str| -> String {
        let folder = without_wildcard(entry);
        follow(folder, folder);
        let folder = read_at(package, folder);
        let jars = match jars(&folder) {
            Ok(jars) => jars,
            Err(error) if absent(&error) => return marked(MISSING, entry),
            Err(_) => return marked(UNVERIFIABLE, entry),
        };
        let mut hasher = Sha256::new();
        let mut verified = true;
        for jar in jars {
            let hash = entry_hash(&folder.join(&jar).to_string_lossy());
            verified &= !hash.starts_with(UNVERIFIABLE);
            hasher.update(jar.as_encoded_bytes());
            hasher.update([0]);
            hasher.update(hash.as_bytes());
            hasher.update([0]);
        }
        match verified {
            true => marked(&format!("{:x}", hasher.finalize()), entry),
            false => marked(UNVERIFIABLE, entry),
        }
    };
    let values = contextual(runtime, &spec.args, &spec.env);
    let load = ruby_load_path(&values, &spec.env, package);
    for (variable, names, value) in &values {
        let prefix = variable.map(|name| format!("${name}=")).unwrap_or_default();
        let mut insert = |name: &str, hash: String| {
            hashes.insert(format!("{prefix}{name}"), hash);
        };
        match names {
            Names::ClassPath => {
                for entry in list_entries(*names, value) {
                    let hash = match without_wildcard(entry) == entry {
                        true => entry_hash(entry),
                        false => wildcard_hash(entry),
                    };
                    insert(entry, hash);
                }
            }
            // Their folders in the extension; the system's are the system's.
            Names::LibraryPath | Names::IncludePath => {
                for entry in list_entries(*names, value) {
                    // Ruby would search it, and which folder it is isn't known.
                    if *names == Names::IncludePath && expand_home(entry, &spec.env).is_none() {
                        insert(entry, marked(UNVERIFIABLE, entry));
                    } else if let Some(hash) = hashed(entry) {
                        insert(entry, hash);
                    }
                }
            }
            Names::Require => {
                let hash = match ruby_require(value, &load, &spec.env, package) {
                    Required::File(file) => entry_hash(&file.to_string_lossy()),
                    Required::Native(file) => {
                        marked(UNVERIFIABLE, &entry_hash(&file.to_string_lossy()))
                    }
                    Required::Unresolved => marked(UNVERIFIABLE, &marked(UNRESOLVED_NAME, value)),
                    Required::Unreadable(file) => {
                        format!("{} {}", unverifiable(), shown(&file))
                    }
                };
                insert(&format!("{}{value}", verbatim!("-r ")), hash);
            }
        }
    }
    // An extension folder, or a snapshot, whose own path a value naming it
    // can't hold: it would be split into names read from the starting folder.
    let (_, whole) = bound(spec.clone(), package);
    let split = [package.live, package.snapshot].into_iter().any(|folder| {
        let folder = folder.to_string_lossy();
        // Any list naming the package, a runtime's or any program's.
        let live = package.live.to_string_lossy();
        let lists = (spec.args.iter())
            .chain(spec.env.iter().map(|(_, value)| value))
            .any(|text| text.contains(&*live) && text.replace(&*live, "").contains(LIST_SEPARATOR));
        let listed = (!values.is_empty() || lists) && folder.contains(LIST_SEPARATOR);
        listed
            || (spec.env.iter()).any(|(variable, value)| {
                env_kind(variable) == EnvKind::Options
                    && quoting(variable) == Quoting::Plain
                    && folder.contains(|c| Quoting::Plain.separates(c))
                    && value.contains(&*package.live.to_string_lossy())
            })
    });
    // What can't all be watched could change unseen.
    if !outside_files(spec, package).1 {
        hashes.insert(verbatim!("outside watch").to_owned(), unverifiable());
    }
    // Nor may a launch reach the live directory.
    if split || !whole {
        hashes.insert(verbatim!("extension folder").to_owned(), unverifiable());
    }
    hashes.extend(chains.into_inner());
    (hashes, links.into_inner())
}

/// An adapter waiting for the user's decision.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingAdapterConsent {
    pub extension_id: String,
    pub extension_name: String,
    pub extension_version: String,
    pub extension_license: String,
    /// The extension's directory, canonical.
    pub extension_dir: PathBuf,
    /// The adapter's name.
    pub adapter: String,
    /// The languages it debugs.
    pub languages: Vec<String>,
    /// What it would run.
    pub invocation: Invocation,
    /// What the user granted it before it changed, which is what starts,
    /// if it still runs as granted, until they decide.
    pub previous: Option<Invocation>,
    /// The user declined this very invocation: it isn't to be asked about
    /// again, only offered where the extensions are listed.
    pub declined: bool,
}

/// The last decision for one extension's adapter, and what it was for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    /// Canonical.
    extension_dir: PathBuf,
    adapter: String,
    decision: Decision,
    invocation: Invocation,
}

impl Entry {
    fn key(&self) -> Key {
        (self.extension_dir.clone(), self.adapter.clone())
    }
}

/// An extension's canonical directory and its adapter's name.
type Key = (PathBuf, String);

/// The consent file's contents.
#[derive(Default, Serialize, Deserialize)]
struct ConsentFile {
    #[serde(default)]
    adapter: Vec<Entry>,
}

/// The consent file at a path.
struct ConsentStore {
    path: PathBuf,
}

impl ConsentStore {
    fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The decisions in the file: none if it's missing, or, with a warning,
    /// if it can't be read.
    fn load(&self) -> BTreeMap<Key, Entry> {
        self.read().unwrap_or_else(|error| {
            log::warn!(
                "can't read {}: {error}; asking about extensions' debug adapters again",
                self.path.display()
            );
            BTreeMap::new()
        })
    }

    /// The decisions in the file, none if it's missing; why if it can't be
    /// read.
    fn read(&self) -> io::Result<BTreeMap<Key, Entry>> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
            Err(error) => return Err(error),
        };
        let file: ConsentFile = toml::from_str(&text).map_err(io::Error::other)?;
        Ok((file.adapter.into_iter())
            .map(|entry| (entry.key(), entry))
            .collect())
    }

    /// Records `entry` over its adapter's last, keeping every other entry,
    /// another writer's too: the file is read again and written under a
    /// lock, through a temporary file renamed over it.
    fn record(&self, entry: Entry) -> io::Result<()> {
        locked(&self.path, || {
            let mut entries = self.load();
            entries.insert(entry.key(), entry);
            let file = ConsentFile {
                adapter: entries.into_values().collect(),
            };
            let text = toml::to_string(&file).map_err(io::Error::other)?;
            // Its folder is there, private, since the lock is in it.
            let options = WriteOptions {
                private: true,
                sync_dir: true,
                create_dirs: false,
            };
            write_atomic(&self.path, format!("{HEADER}{text}").as_bytes(), options)
        })?
    }
}

/// The package hashes the consent file at `file` grants; `None` if it can't be
/// read.
fn granted_packages(file: &Path) -> Option<HashSet<String>> {
    let entries = ConsentStore::new(file).read().ok()?;
    Some(
        (entries.into_values())
            .filter(|entry| entry.decision == Decision::Granted)
            .map(|entry| entry.invocation.package_hash)
            .collect(),
    )
}

/// Runs `f` holding an exclusive lock on `<path>.lock`, made beside `path`
/// and never removed, blocking while another, in this process or another,
/// holds it.
fn locked<T>(path: &Path, f: impl FnOnce() -> T) -> io::Result<T> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".lock");
    let lock_path = path.with_file_name(name);
    create_private_dir(lock_path.parent().unwrap_or(Path::new(".")))?;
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

/// An adapter as last worked out off the main thread.
#[derive(Clone)]
struct Evaluated {
    /// As the host gave it.
    given: ExtensionAdapter,
    /// Its directory canonical, and what it names there by absolute path
    /// ([`anchored`]).
    adapter: ExtensionAdapter,
    invocation: Invocation,
    /// The spec that runs it from its package's snapshot ([`bound`]): as its
    /// invocation names it if there's none.
    bound: AdapterSpec,
    /// Why its package couldn't be snapshotted, when it couldn't.
    unsnapshotted: Option<String>,
    /// The links its invocation was worked out through.
    links: Links,
    /// What it reads outside its extension that's watched here
    /// ([`outside_files`]).
    outside: Vec<PathBuf>,
}

impl Evaluated {
    fn key(&self) -> Key {
        (
            self.adapter.extension_dir.clone(),
            self.adapter.spec.name.clone(),
        )
    }
}

/// What an evaluation found.
struct Evaluation {
    adapters: Vec<Evaluated>,
    /// The file's decisions.
    entries: BTreeMap<Key, Entry>,
    /// For each adapter whose granted invocation differs from its own, that
    /// invocation and the spec that runs it from its snapshot, if that's
    /// still there, whole.
    kept: HashMap<Key, (Invocation, AdapterSpec)>,
}

/// What a handed adapter's start is held to: its extension's canonical
/// directory, where it's installed as kiln gave it, and the invocation
/// granted.
#[derive(Clone, Debug)]
struct Grant {
    dir: PathBuf,
    installed: PathBuf,
    invocation: Invocation,
}

/// Whether the extension kiln gave as installed at `installed` still is,
/// and still leads to the canonical directory `dir`: its manifest there,
/// and, for an installation that's a symlink, the link still in place and
/// pointing where it did.
fn still_installed(installed: &Path, dir: &Path) -> bool {
    installed.join(MANIFEST_FILE).is_file()
        && dunce::canonicalize(installed).is_ok_and(|now| now == dir)
}

/// The grant of each adapter handed to the registry, by name: the first
/// extension's to contribute that name, as the registry uses only that
/// one. Shared with every check and launcher gate given out.
type Grants = Arc<Mutex<HashMap<String, Grant>>>;

/// The extensions' adapters, the user's decisions on them, and which are
/// handed to the sessions' registry and which wait. Changes with each, so
/// a view can observe it.
#[derive(Default)]
pub struct DebugConsent {
    file: Option<PathBuf>,
    /// As the host last gave them.
    adapters: Vec<ExtensionAdapter>,
    evaluated: Vec<Evaluated>,
    /// The file's decisions as the last evaluation read them.
    entries: BTreeMap<Key, Entry>,
    /// This session's decisions, over the file's.
    decided: BTreeMap<Key, Entry>,
    /// As the last evaluation found them.
    kept: HashMap<Key, (Invocation, AdapterSpec)>,
    /// What the registry gets, in extension order.
    handed: Vec<AdapterSpec>,
    grants: Grants,
    /// The packages' snapshots, in [`PACKAGES`].
    snapshots: Snapshots,
    pending: Vec<PendingAdapterConsent>,
    evaluating: Option<Task<()>>,
    /// Watches what the adapters read outside their extensions, and wakes
    /// [`DebugConsent::wake`] when it changes.
    outside: Option<ConfigWatcher>,
    /// What a check tells when a start finds what it would run changed,
    /// so the adapters are worked out again and the change asked about.
    wake: Option<async_channel::Sender<()>>,
    _woken: Option<Task<()>>,
    /// Following kiln ([`follow_kiln`]).
    follower: Option<gpui::Entity<KilnFollower>>,
}

impl Global for DebugConsent {}

/// Has the extensions' adapters' decisions read from and written to
/// `path` (`<state dir>/`[`DEBUG_CONSENT_FILE`]). Without it, decisions last
/// only for the session. The previous file's grants are withdrawn at once;
/// the adapters already given are worked out again under the new one's.
pub fn set_debug_consent_file(cx: &mut App, path: PathBuf) {
    let state = cx.default_global::<DebugConsent>();
    state.file = Some(path);
    state.decided.clear();
    state.entries.clear();
    // Not asked about before the new file's decisions are read.
    state.evaluated.clear();
    apply(cx);
    evaluate(cx);
}

/// The debug adapters extensions contribute, in extension order. One no
/// longer given, or given changed, is withdrawn at once. Each one's
/// [`Invocation`] is then worked out off the main thread, and the sessions'
/// registry gets only those the user granted; the rest are
/// [pending](pending_adapter_consents).
pub fn set_extension_adapters(cx: &mut App, adapters: Vec<ExtensionAdapter>) {
    follow_kiln(cx);
    let state = cx.default_global::<DebugConsent>();
    (state.evaluated).retain(|evaluated| adapters.contains(&evaluated.given));
    state.adapters = adapters;
    apply(cx);
    evaluate(cx);
}

/// Withdraws at once each adapter `keep` refuses, before kiln's own reload
/// reaches [`set_extension_adapters`] (which waits for it to hash the
/// extensions' files): kept out until it's given again.
fn withdraw(cx: &mut App, keep: impl Fn(&ExtensionAdapter) -> bool) {
    let Some(state) = cx.try_global::<DebugConsent>() else {
        return;
    };
    if state.adapters.iter().all(&keep) {
        return;
    }
    let state = cx.global_mut::<DebugConsent>();
    state.adapters.retain(&keep);
    state.evaluated.retain(|evaluated| keep(&evaluated.given));
    // An evaluation under way began from the adapters as they were.
    state.evaluating = None;
    apply(cx);
    evaluate(cx);
}

/// Whether `adapter` may stay given now: not of an extension kiln has
/// disabled, nor of a workspace folder no longer trusted, nor of a
/// workspace extension kiln no longer has loaded (its folder no longer the
/// workspace, say). kiln publishes what it has loaded at once, before it
/// hashes the files and gives the app the extensions anew.
fn still_given(adapter: &ExtensionAdapter, cx: &App) -> bool {
    if kiln::extensions::disabled(cx).contains(&adapter.extension_id) {
        return false;
    }
    if !adapter.workspace {
        return true;
    }
    // `<folder>/.<app>/extensions/<dir>`.
    let folder = (adapter.extension_dir.ancestors()).nth(3);
    let trusted =
        folder.is_some_and(|folder| kiln::shell::trust::decided(folder, cx) == Some(true));
    trusted
        && (kiln::extensions::loaded_from(cx).iter()).any(|(source, manifest)| {
            *source == ExtensionSource::Workspace && manifest.dir == adapter.extension_dir
        })
}

/// Withdraws each adapter that may no longer stay given ([`still_given`]).
fn withdraw_ungiven(cx: &mut App) {
    let Some(state) = cx.try_global::<DebugConsent>() else {
        return;
    };
    let adapters = state.adapters.clone();
    let gone: Vec<ExtensionAdapter> = (adapters.into_iter())
        .filter(|adapter| !still_given(adapter, cx))
        .collect();
    withdraw(cx, |adapter| !gone.contains(adapter));
}

/// Follows kiln's disabled and loaded extensions and the trust decisions,
/// once, so that an adapter of an extension disabled, of a workspace
/// folder whose trust is withdrawn, or of a workspace no longer loaded, is
/// withdrawn as that happens.
fn follow_kiln(cx: &mut App) {
    if cx.default_global::<DebugConsent>().follower.is_some() {
        return;
    }
    let follower = cx.new(|cx| KilnFollower {
        _trust: kiln::shell::trust::observe(cx, |_, cx| withdraw_ungiven(cx)),
        _extensions: kiln::extensions::observe(cx, withdraw_ungiven),
    });
    cx.global_mut::<DebugConsent>().follower = Some(follower);
}

/// Holds the subscriptions [`follow_kiln`] makes.
struct KilnFollower {
    _trust: gpui::Subscription,
    _extensions: gpui::Subscription,
}

/// The adapters waiting for the user's decision, in extension order; one
/// [declined](PendingAdapterConsent::declined) isn't to be asked about
/// again.
///
/// Looks again at the links each was worked out through ([`look_again`]): one
/// pointed elsewhere has them worked out again, so it's asked about.
pub fn pending_adapter_consents(cx: &App) -> Vec<PendingAdapterConsent> {
    let Some(state) = cx.try_global::<DebugConsent>() else {
        return Vec::new();
    };
    look_again(state);
    state.pending.clone()
}

/// The first adapter waiting for a first decision that `free` takes, as
/// last worked out: unlike [`pending_adapter_consents`], it doesn't look at
/// the links again, as what follows [`DebugConsent`] asks for this while
/// they're being worked out, and looking would begin that again.
pub(crate) fn undecided_adapter(
    cx: &App,
    free: impl Fn(&PendingAdapterConsent) -> bool,
) -> Option<PendingAdapterConsent> {
    (cx.try_global::<DebugConsent>()?.pending.iter())
        .find(|pending| !pending.declined && free(pending))
        .cloned()
}

/// The extensions' adapter specs the sessions' registry gets, in extension
/// order: each granted one as granted, run from its package's snapshot.
pub fn extension_adapter_specs(cx: &App) -> Vec<AdapterSpec> {
    cx.try_global::<DebugConsent>()
        .map(|state| {
            look_again(state);
            state.handed.clone()
        })
        .unwrap_or_default()
}

/// Looks again, at once, at the links each adapter was worked out through
/// ([`Links`]): if one now leads elsewhere, to an empty folder or to the very
/// files another led to, they're worked out again, so it's asked about. Asked
/// at each start, and wherever the consents are listed, so no file watcher has
/// to notice. A start meanwhile runs the snapshot, whose own links don't move,
/// and is refused if one outside it did.
fn look_again(state: &DebugConsent) {
    // Those asked about or declined too, so a change to them is asked about.
    let moved = (state.evaluated.iter()).any(|evaluated| links_moved(&evaluated.links));
    if moved && let Some(wake) = &state.wake {
        wake.try_send(()).ok();
    }
}

/// Lets `pending`'s adapter run exactly what it shows, from now on and in
/// later sessions. Each launch checks it still runs that. The decision is
/// written to the consent file before this returns, and holds for this
/// session even if that write fails, which is returned.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidData`], with nothing granted, if any of what it
/// shows couldn't be read or verified, or its package couldn't be snapshotted,
/// the error then saying why; as the write's, once granted.
pub fn grant_extension_adapter(cx: &mut App, pending: &PendingAdapterConsent) -> io::Result<()> {
    if !verifiable(&pending.invocation) {
        log::warn!(
            "extension {}'s debug adapter {} can't be allowed: not all it runs can be read",
            pending.extension_id,
            pending.adapter
        );
        let key = (pending.extension_dir.clone(), pending.adapter.clone());
        let why = (cx.try_global::<DebugConsent>())
            .and_then(|state| {
                (state.evaluated.iter()).find(|evaluated| {
                    evaluated.key() == key && evaluated.invocation == pending.invocation
                })
            })
            .and_then(|evaluated| evaluated.unsnapshotted.clone());
        return Err(match why {
            Some(why) => io::Error::new(io::ErrorKind::InvalidData, why),
            None => io::ErrorKind::InvalidData.into(),
        });
    }
    decide(cx, pending, Decision::Granted)
}

/// Keeps `pending`'s adapter from running what it shows, and from being
/// asked about again until that changes. What was granted it before no
/// longer launches, in a session already resolved too. Written as
/// [`grant_extension_adapter`] writes.
pub fn decline_extension_adapter(cx: &mut App, pending: &PendingAdapterConsent) -> io::Result<()> {
    decide(cx, pending, Decision::Declined)
}

/// What a registry for a debug start gets of the extensions' adapters.
#[derive(Clone, Default)]
pub(crate) struct HandedAdapters {
    /// The granted specs, in extension order.
    pub(crate) specs: Vec<AdapterSpec>,
    /// What each is held to as it's resolved.
    pub(crate) check: Option<ExtensionCheck>,
}

impl HandedAdapters {
    /// Gives `registry` these specs and their check.
    pub(crate) fn hand_to(&self, registry: &mut fe_dap::Registry) {
        registry.set_extension_specs(self.specs.clone());
        if let Some(check) = &self.check {
            registry.set_extension_check(check.clone());
        }
    }

    /// Whether an extension's adapter named `name` is among them, which
    /// then replaces the built-in of that name.
    pub(crate) fn names(&self, name: &str) -> bool {
        self.specs.iter().any(|spec| spec.name == name)
    }
}

/// What checks each start and launch of the extensions' adapters.
#[derive(Clone, Default)]
struct Check {
    grants: Grants,
    snapshots: Snapshots,
    wake: Option<async_channel::Sender<()>>,
}

impl Check {
    fn new(cx: &App) -> Self {
        // With no consent state, nothing is granted.
        (cx.try_global::<DebugConsent>())
            .map(|state| Self {
                grants: state.grants.clone(),
                snapshots: state.snapshots.clone(),
                wake: state.wake.clone(),
            })
            .unwrap_or_default()
    }

    /// The snapshot a launch of an extension's adapter runs from, held, or why
    /// it's refused: `spec` is the extension's spec as it was handed (its
    /// command, arguments and environment, on the snapshot), whatever the
    /// user's settings put over it. It's refused unless its adapter has a
    /// grant, its extension is still installed, the snapshot of the package
    /// granted is there and whole, hashed again, `spec` is what runs the
    /// invocation granted from it, and what that names outside the package is
    /// as it was. A refusal of a granted one works the adapters out again, so
    /// a change is asked about, and so does a launch whose installed package
    /// changed since the grant. Reads the package and the files it names.
    fn held(&self, spec: &AdapterSpec) -> Result<HeldSnapshot, String> {
        let grant = lock(&self.grants).get(&spec.name).cloned();
        let installed = |grant: &Grant| still_installed(&grant.installed, &grant.dir);
        let Some(grant) = grant.filter(installed) else {
            return Err(tr!(
                "workbench-debug-consent-not-granted",
                adapter = spec.name.as_str()
            )
            .to_string());
        };
        let Some(held) = self.snapshots.hold(&grant.invocation.package_hash) else {
            self.wake();
            return Err(tr!(
                "workbench-debug-consent-snapshot-missing",
                adapter = spec.name.as_str()
            )
            .to_string());
        };
        let package = Package {
            live: &grant.dir,
            snapshot: &held.dir,
            recorded: None,
        };
        // What was granted, as it's launched, is this very spec: so what
        // follows, of what was granted, is of what's launched.
        let granted = granted_spec(&grant.invocation, spec);
        let (runs, whole) = bound(granted.clone(), &package);
        if whole
            && runs == *spec
            && verifiable(&grant.invocation)
            && hashes_and_links(&granted, &package).0 == grant.invocation.script_hashes
        {
            // The installed package changed since: what was granted runs, and
            // the change is asked about, with no reload.
            if package_hash(&grant.dir) != grant.invocation.package_hash {
                self.wake();
            }
            return Ok(held);
        }
        self.wake();
        Err(tr!(
            "workbench-debug-consent-changed-since",
            adapter = spec.name.as_str()
        )
        .to_string())
    }

    fn wake(&self) {
        if let Some(wake) = &self.wake {
            wake.try_send(()).ok();
        }
    }
}

/// The granted adapters, as last evaluated, and the check that holds each
/// to its grant, worked out again as a start resolves it: for a registry
/// built off the main thread. The launcher's gate ([`gate`]) checks again
/// at each launch.
pub(crate) fn handed_adapters(cx: &App) -> HandedAdapters {
    let Some(state) = cx.try_global::<DebugConsent>() else {
        return HandedAdapters::default();
    };
    look_again(state);
    let check = Check::new(cx);
    HandedAdapters {
        specs: state.handed.clone(),
        check: Some(Arc::new(move |spec: &AdapterSpec| {
            check.held(spec).map(|_| ())
        })),
    }
}

/// What a session of an extension's adapter is held to.
pub(crate) struct Held {
    /// The extension's spec as it was handed.
    pub(crate) contributed: AdapterSpec,
    /// The spec the session resolved and launches: the same, with the
    /// user's settings over it.
    pub(crate) resolved: AdapterSpec,
}

/// With nothing of the user's over it.
impl From<AdapterSpec> for Held {
    fn from(spec: AdapterSpec) -> Self {
        Self {
            contributed: spec.clone(),
            resolved: spec,
        }
    }
}

/// `inner`, a session's launcher, gated when its adapter is an
/// extension's held to its grant ([`fe_dap::Registry::held_to_consent`]):
/// then each launch, a relaunch too, runs only if it launches the spec the
/// session resolved, and the extension's own spec, worked out again then,
/// runs the invocation the adapter is granted now. So a decline, a package
/// changed after the start was resolved, or a grant since given to a
/// changed contribution, stops it, whichever of its parts the user's
/// settings replace. Any other session's, a built-in's, the host's or one
/// all the user's, isn't gated.
pub(crate) fn gate(
    cx: &App,
    inner: Arc<dyn AdapterLauncher>,
    held: Option<impl Into<Held>>,
) -> Arc<dyn AdapterLauncher> {
    let Some(held) = held else {
        return inner;
    };
    Arc::new(ConsentGate {
        inner,
        held: held.into(),
        check: Check::new(cx),
    })
}

/// See [`gate`].
struct ConsentGate {
    inner: Arc<dyn AdapterLauncher>,
    held: Held,
    check: Check,
}

impl AdapterLauncher for ConsentGate {
    fn launch(
        &self,
        spec: &AdapterSpec,
        cwd: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<AdapterIo> {
        // Whole, its environment too: the user's overrides are in what the
        // session resolved, and nothing is put over that since.
        let held = match *spec == self.held.resolved {
            true => self.check.held(&self.held.contributed),
            false => Err(tr!(
                "workbench-debug-consent-not-granted",
                adapter = spec.name.as_str()
            )
            .to_string()),
        };
        let held = held.map_err(|why| {
            self.check.wake();
            io::Error::new(io::ErrorKind::PermissionDenied, why)
        })?;
        let mut io = self.inner.launch(spec, cwd, cancel)?;
        io.process = Box::new(FromSnapshot {
            inner: io.process,
            _running: Running::new(held.hold, self.check.snapshots.clone()),
        });
        Ok(io)
    }
}

/// A gated launch's process: its snapshot is kept until it's gone.
struct FromSnapshot {
    inner: Box<dyn AdapterProcess>,
    /// After `inner`, so let go once the process is torn down.
    _running: Running,
}

impl AdapterProcess for FromSnapshot {
    fn id(&self) -> Option<u32> {
        self.inner.id()
    }

    fn exited(&mut self) -> Pin<Box<dyn Future<Output = ExitInfo> + Send + '_>> {
        self.inner.exited()
    }

    fn kill(&mut self) {
        self.inner.kill();
    }
}

/// Records a decision on `pending`, in this session at once and in the
/// consent file before returning, on the main thread, so a quit right
/// after doesn't lose it. The adapters are then worked out again, so a
/// change made while the user decided is asked about.
fn decide(cx: &mut App, pending: &PendingAdapterConsent, decision: Decision) -> io::Result<()> {
    let entry = Entry {
        extension_dir: pending.extension_dir.clone(),
        adapter: pending.adapter.clone(),
        decision,
        invocation: pending.invocation.clone(),
    };
    let state = cx.default_global::<DebugConsent>();
    state.decided.insert(entry.key(), entry.clone());
    let written = match &state.file {
        Some(file) => ConsentStore::new(file).record(entry).inspect_err(|error| {
            log::error!(
                "can't record the decision on {}'s debug adapter {} in {}: {error}",
                pending.extension_id,
                pending.adapter,
                file.display()
            );
        }),
        None => Ok(()),
    };
    apply(cx);
    evaluate(cx);
    written
}

/// Works out the adapters' invocations and reads the decisions off the
/// main thread, then [`apply`]s them, dropping an evaluation under way.
fn evaluate(cx: &mut App) {
    wake(cx);
    let login = crate::debug_session::adapter_login(cx);
    let state = cx.default_global::<DebugConsent>();
    let adapters = state.adapters.clone();
    let file = state.file.clone();
    let decided = state.decided.clone();
    let snapshots = state.snapshots.clone();
    let task = cx.spawn(async move |cx| {
        let evaluation = cx
            .background_spawn(
                async move { evaluation(adapters, file, decided, &snapshots, &login) },
            )
            .await;
        cx.update(|cx| {
            let state = cx.global_mut::<DebugConsent>();
            // Only those still given: one withdrawn meanwhile stays out.
            let given = &state.adapters;
            state.evaluated = (evaluation.adapters.into_iter())
                .filter(|evaluated| given.contains(&evaluated.given))
                .collect();
            state.entries = evaluation.entries;
            state.kept = evaluation.kept;
            apply(cx);
            watch_outside(cx);
        });
    });
    cx.global_mut::<DebugConsent>().evaluating = Some(task);
}

/// Watches what the adapters just worked out read outside their extensions,
/// so a change there works them out again, and is asked about. The watcher
/// reports each path newly watched once, which catches a change made since it
/// was read.
fn watch_outside(cx: &mut App) {
    let wake = wake(cx);
    let state = cx.global_mut::<DebugConsent>();
    let mut files: Vec<PathBuf> = (state.evaluated.iter())
        .flat_map(|evaluated| evaluated.outside.iter().cloned())
        .collect();
    files.sort();
    files.dedup();
    if state.outside.is_none() && !files.is_empty() {
        state.outside = ConfigWatcher::new(Vec::new(), move |_| {
            wake.try_send(()).ok();
        })
        .inspect_err(|error| log::warn!("not watching debug adapters' libraries: {error}"))
        .ok();
    }
    if let Some(watcher) = &state.outside {
        watcher.extra_files().set(files);
    }
}

/// What [`evaluate`] works out: blocking, as it may run the login shell
/// and reads the files the adapters name. Snapshots each adapter's package
/// (its invocation's package hash is the snapshot's), then collects the
/// snapshots nothing keeps.
fn evaluation(
    adapters: Vec<ExtensionAdapter>,
    file: Option<PathBuf>,
    decided: BTreeMap<Key, Entry>,
    snapshots: &Snapshots,
    login: &LoginPath,
) -> Evaluation {
    let mut store = snapshots
        .begin_in(PACKAGES, file.as_deref())
        .inspect_err(|error| log::warn!("no store for extension package snapshots: {error}"))
        .ok();
    let entries = file
        .map(|file| ConsentStore::new(file).load())
        .unwrap_or_default();
    let adapters: Vec<Evaluated> = (adapters.into_iter())
        .map(|given| evaluated(given, store.as_mut(), login))
        .collect();
    let mut kept = HashMap::new();
    for adapter in &adapters {
        let key = adapter.key();
        if let Some(entry) = decided.get(&key).or_else(|| entries.get(&key))
            && entry.decision == Decision::Granted
            && entry.invocation != adapter.invocation
            && let Some(snapshot) =
                (store.as_mut()).and_then(|store| store.verified(&entry.invocation.package_hash))
        {
            let package = Package {
                live: &adapter.adapter.extension_dir,
                snapshot: &snapshot,
                recorded: None,
            };
            let spec = granted_spec(&entry.invocation, &adapter.adapter.spec);
            let (runs, _) = bound(spec, &package);
            kept.insert(key, (entry.invocation.clone(), runs));
        }
    }
    let mut keep: HashSet<String> = (adapters.iter())
        .map(|adapter| adapter.invocation.package_hash.clone())
        .collect();
    keep.extend(
        (decided.values().chain(entries.values()))
            .filter(|entry| entry.decision == Decision::Granted)
            .map(|entry| entry.invocation.package_hash.clone()),
    );
    if let Some(mut store) = store {
        store.keep(keep);
        store.collect();
    }
    Evaluation {
        adapters,
        entries,
        kept,
    }
}

/// The adapter `given`, worked out from the snapshot of its package in
/// `store`; if there's none, from where it's installed, never to be granted.
fn evaluated(
    given: ExtensionAdapter,
    store: Option<&mut Session<'_>>,
    login: &LoginPath,
) -> Evaluated {
    let mut adapter = given.clone();
    if let Ok(dir) = dunce::canonicalize(&adapter.extension_dir) {
        adapter.extension_dir = dir;
    }
    let live = adapter.extension_dir.clone();
    let snapshot = match store {
        Some(store) => store.snapshot(&live),
        None => Err(io::Error::other(verbatim!("no snapshot store"))),
    };
    let (package_hash, snapshot, unsnapshotted) = match snapshot {
        Ok((hash, snapshot)) => (hash, snapshot, None),
        Err(error) => {
            log::warn!(
                "can't snapshot extension {}'s package for its debug adapter {}: {error}",
                adapter.extension_id,
                adapter.spec.name
            );
            let hash = PACKAGE_INCOMPLETE.to_owned();
            (hash, live.clone(), Some(error.to_string()))
        }
    };
    let package = Package {
        live: &live,
        snapshot: &snapshot,
        recorded: None,
    };
    adapter.spec = anchored(adapter.spec, &package);
    // Found as it's launched, where the snapshot is.
    let (mut runs, _) = bound(adapter.spec.clone(), &package);
    if let Some(found) = find_program(login, &runs, &snapshot) {
        adapter.spec.command = installed(&package, &found);
        runs.command = found;
    }
    let (script_hashes, links) = hashes_and_links(&adapter.spec, &package);
    let (outside, _) = outside_files(&adapter.spec, &package);
    let invocation = Invocation {
        command: adapter.spec.command.clone(),
        args: adapter.spec.args.clone(),
        env: adapter.spec.env.iter().cloned().collect(),
        script_hashes,
        package_hash,
    };
    // As a launch works it out again.
    let (runs, _) = bound(granted_spec(&invocation, &runs), &package);
    Evaluated {
        given,
        adapter,
        invocation,
        bound: runs,
        unsnapshotted,
        links,
        outside,
    }
}

/// `spec` running `granted`'s command, arguments and environment.
fn granted_spec(granted: &Invocation, spec: &AdapterSpec) -> AdapterSpec {
    AdapterSpec {
        command: granted.command.clone(),
        args: granted.args.clone(),
        env: granted.env.clone().into_iter().collect(),
        ..spec.clone()
    }
}

/// Hands the registry the adapters the decisions allow, with their grants,
/// and lists the others as pending.
fn apply(cx: &mut App) {
    let state = cx.default_global::<DebugConsent>();
    let mut handed = Vec::new();
    let mut pending = Vec::new();
    let mut grants: HashMap<String, Grant> = HashMap::new();
    for evaluated in &state.evaluated {
        let key = evaluated.key();
        let adapter = &evaluated.adapter;
        // Removed from disk, its installation's symlink too, it's neither
        // asked about nor handed, though kiln hasn't yet given the
        // extensions without it.
        if !still_installed(&evaluated.given.extension_dir, &adapter.extension_dir) {
            continue;
        }
        let entry = state.decided.get(&key).or_else(|| state.entries.get(&key));
        let ask = |previous: Option<Invocation>, declined: bool| PendingAdapterConsent {
            extension_id: adapter.extension_id.clone(),
            extension_name: adapter.extension_name.clone(),
            extension_version: adapter.extension_version.clone(),
            extension_license: adapter.extension_license.clone(),
            extension_dir: adapter.extension_dir.clone(),
            adapter: adapter.spec.name.clone(),
            languages: adapter.spec.languages.clone(),
            invocation: evaluated.invocation.clone(),
            previous,
            declined,
        };
        // A stored grant of what couldn't be verified is no grant.
        let entry = entry
            .filter(|entry| entry.decision != Decision::Granted || verifiable(&entry.invocation));
        let granted = match entry {
            Some(entry) if entry.invocation == evaluated.invocation => match entry.decision {
                Decision::Granted => &entry.invocation,
                Decision::Declined => {
                    pending.push(ask(None, true));
                    continue;
                }
            },
            // What was granted starts, if it still runs as granted, until
            // the user decides on the change.
            Some(entry) if entry.decision == Decision::Granted => {
                pending.push(ask(Some(entry.invocation.clone()), false));
                &entry.invocation
            }
            _ => {
                pending.push(ask(None, false));
                continue;
            }
        };
        // A program that wasn't found when it was granted can't run as
        // granted: whatever is found now is something else.
        if !granted.command.is_absolute() {
            continue;
        }
        // The registry uses only the first of a name, so that's the one its
        // starts are checked against; a later one isn't handed at all.
        if grants.contains_key(&adapter.spec.name) {
            log::warn!(
                "extension {}'s debug adapter {} is ignored: an earlier extension has one of \
                 that name",
                adapter.extension_id,
                adapter.spec.name
            );
            continue;
        }
        // On the snapshot of the package granted. Without it (yet) it's
        // handed by where it's installed, which no check lets start.
        let spec = match state.kept.get(&key) {
            _ if *granted == evaluated.invocation => evaluated.bound.clone(),
            Some((kept, spec)) if kept == granted => spec.clone(),
            _ => granted_spec(granted, &adapter.spec),
        };
        let grant = Grant {
            dir: adapter.extension_dir.clone(),
            installed: evaluated.given.extension_dir.clone(),
            invocation: granted.clone(),
        };
        grants.insert(adapter.spec.name.clone(), grant);
        handed.push(spec);
    }
    state.handed = handed;
    state.pending = pending;
    *lock(&state.grants) = grants;
    // Tells the views that follow the consents.
    gpui::BorrowAppContext::update_global::<DebugConsent, _>(cx, |_, _| {});
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The channel checks wake the app through, listened to the first time.
fn wake(cx: &mut App) -> async_channel::Sender<()> {
    if let Some(wake) = &cx.default_global::<DebugConsent>().wake {
        return wake.clone();
    }
    let (sender, woken) = async_channel::unbounded::<()>();
    let task = cx.spawn(async move |cx| {
        while woken.recv().await.is_ok() {
            while woken.try_recv().is_ok() {}
            cx.update(evaluate);
        }
    });
    let state = cx.global_mut::<DebugConsent>();
    state.wake = Some(sender.clone());
    state._woken = Some(task);
    sender
}
