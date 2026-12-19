//! `cargo build --message-format=json-render-diagnostics`: a JSON object per
//! stdout line, plus the human lines on stderr, read into a per-crate
//! timeline for the build waterfall.
//!
//! ```text
//! {"reason":"compiler-artifact","package_id":"registry+…#serde_json@1.0.151","fresh":false,…}
//! {"reason":"compiler-message","message":{"level":"warning","rendered":"…","spans":[…]},…}
//! {"reason":"build-finished","success":true}
//! ```
//!
//! Stderr's `Compiling name vX.Y.Z (…)` line says when a crate started; cargo
//! doesn't say so on stdout. A crate that was fresh has no such line and its
//! artifact is reported at once, so its span is zero-length. With cargo's
//! `timing-info` records in the stream (`--timings=json`, unstable) their
//! durations are used for the ends instead.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::clean_line;

/// One crate's part of a build.
#[derive(Clone, Debug, PartialEq)]
pub struct CrateSpan {
    /// The package's name (`serde_json`).
    pub name: String,
    /// The package's version, empty when cargo didn't say.
    pub version: String,
    /// When compiling it started, from the start of the build.
    pub start: Duration,
    /// When its artifact was done (`start` for a fresh crate).
    pub end: Duration,
    /// It was up to date: nothing was compiled.
    pub fresh: bool,
    /// It is a path dependency (a `path+file://` package id): the crate the
    /// user is editing, rather than one from a registry or git.
    pub local: bool,
    /// A local crate's folder, the one its `Cargo.toml` is in: from its
    /// package id, or from its `Compiling` line until one names it (a crate
    /// that failed may never be named).
    pub dir: Option<PathBuf>,
    /// In a [`CargoParser::snapshot`], it's being compiled: its `Compiling`
    /// line has come and no artifact but its build script's has since. Never
    /// in a finished timeline.
    pub running: bool,
}

impl CrateSpan {
    /// How long the crate took.
    pub fn duration(&self) -> Duration {
        self.end.saturating_sub(self.start)
    }
}

/// A warning or error the compiler printed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildMessage {
    /// The package it came from, empty when cargo didn't say.
    pub package: String,
    /// The index in [`BuildTimeline::spans`] of the very crate it came from:
    /// the one its package id names, or the registry or git one whose
    /// downloaded source has its file. None when neither tells, or more
    /// than one crate could, as for a path package's diagnostic read from
    /// stderr.
    pub span: Option<usize>,
    /// `warning`, `error`, …, as rustc says.
    pub level: String,
    /// The primary span's file, line and column (1-based), if it has one.
    pub file: Option<String>,
    /// See `file`.
    pub line: Option<usize>,
    /// See `file`.
    pub column: Option<usize>,
    /// The diagnostic as rustc rendered it.
    pub rendered: String,
}

/// A build, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuildTimeline {
    /// The crates, in the order cargo first mentioned them.
    pub spans: Vec<CrateSpan>,
    /// The warnings and errors, in order.
    pub messages: Vec<BuildMessage>,
    /// How many warnings there were (a "N warnings emitted" summary isn't one).
    pub warnings: usize,
    /// How many errors there were ("aborting due to" isn't one).
    pub errors: usize,
    /// `build-finished` said it succeeded; false when it failed or never came.
    pub success: bool,
}

#[derive(Debug)]
struct Entry {
    span: CrateSpan,
    /// Summed `timing-info` durations.
    timed: Option<Duration>,
    /// A `compiler-artifact` has said whether the crate was fresh.
    artifact: bool,
    /// An artifact of a target other than its build script has come: its
    /// compiling is done.
    done: bool,
    /// The package id, once an artifact, message or timing record named it.
    id: Option<String>,
    /// A `Compiling` line has said when the crate started.
    compiling: bool,
    /// For an unbound entry from a `Compiling` line: the path in its
    /// parentheses, which a path package id is matched on.
    path: Option<String>,
    /// The package's folder as [`components`], from the `manifest_path` of
    /// its JSON records: the one its `Cargo.toml` is in.
    root: Option<Vec<String>>,
}

impl Entry {
    /// Keeps the package's folder, if `message` has its `manifest_path`.
    fn locate(&mut self, message: &serde_json::Map<String, Value>) {
        let Some(manifest) = message.get("manifest_path").and_then(Value::as_str) else {
            return;
        };
        let mut folder = components(manifest);
        folder.pop();
        self.root = Some(folder.into_iter().map(str::to_owned).collect());
    }

    /// Its span as the build's end leaves it: a crate that never got an
    /// artifact failed, or was cut short, so it wasn't fresh; summed
    /// `timing-info` durations give the end when there are some; a fresh
    /// crate's span is zero-length.
    fn finished(&self) -> CrateSpan {
        let mut span = self.span.clone();
        if !self.artifact || self.compiling {
            span.fresh = false;
        }
        if let Some(end) = self.timed.and_then(|timed| span.start.checked_add(timed)) {
            span.end = end;
        }
        if span.fresh {
            span.end = span.start;
        }
        span
    }
}

/// Reads a build's stdout and stderr lines, each with when it arrived, into a
/// [`BuildTimeline`]. Lines that aren't what the parser knows are skipped.
#[derive(Debug, Default)]
pub struct CargoParser {
    entries: Vec<Entry>,
    /// Index into `entries` by package id.
    by_id: HashMap<String, usize>,
    timeline: BuildTimeline,
    /// The index in `timeline.messages` of the stderr diagnostic being read:
    /// its lines go on until the next diagnostic or cargo's next status line.
    open: Option<usize>,
}

impl CargoParser {
    /// A parser at the start of a build.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads one stdout line, which arrived `at` after the build started.
    pub fn feed_stdout(&mut self, line: &str, at: Duration) {
        let line = clean_line(line);
        let Ok(Value::Object(message)) = serde_json::from_str::<Value>(line.trim()) else {
            return;
        };
        let Some(reason) = message.get("reason").and_then(Value::as_str) else {
            return;
        };
        match reason {
            "compiler-artifact" | "build-script-executed" => {
                let Some(id) = package_id(&message) else {
                    return;
                };
                let index = self.entry(id, at);
                let entry = &mut self.entries[index];
                entry.locate(&message);
                entry.span.end = entry.span.end.max(at);
                if reason == "compiler-artifact" {
                    let fresh = message.get("fresh").and_then(Value::as_bool) == Some(true);
                    entry.span.fresh = (!entry.artifact || entry.span.fresh) && fresh;
                    entry.artifact = true;
                    // Once it's being compiled, an up to date target's
                    // artifact isn't what its `Compiling` line announced.
                    entry.done |= !is_build_script(&message) && !(fresh && entry.compiling);
                }
            }
            "timing-info" => {
                let Some(id) = package_id(&message) else {
                    return;
                };
                // A duration that doesn't fit, or whose sum doesn't, is skipped.
                let Some(secs) = message
                    .get("duration")
                    .and_then(Value::as_f64)
                    .and_then(|secs| Duration::try_from_secs_f64(secs).ok())
                else {
                    return;
                };
                let index = self.entry(id, at);
                let timed = &mut self.entries[index].timed;
                if let Some(sum) = timed.unwrap_or_default().checked_add(secs) {
                    *timed = Some(sum);
                }
            }
            "compiler-message" => self.message(&message, at),
            "build-finished" => {
                self.timeline.success =
                    message.get("success").and_then(Value::as_bool) == Some(true);
            }
            _ => {}
        }
    }

    /// Reads one stderr line, which arrived `at` after the build started.
    pub fn feed_stderr(&mut self, line: &str, at: Duration) {
        let line = clean_line(line);
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Compiling ") {
            self.open = None;
            let mut words = rest.split_whitespace();
            let (Some(name), Some(version)) = (words.next(), words.next()) else {
                return;
            };
            let version = version.strip_prefix('v').unwrap_or(version);
            let path = rest
                .split_once('(')
                .and_then(|(_, path)| path.strip_suffix(')'))
                .map(str::to_owned);
            // The package may already have an entry: a build script's artifact
            // comes before its library is compiled.
            let existing = self.entries.iter().position(|entry| {
                !entry.compiling
                    && entry.span.name == name
                    && entry.span.version == version
                    && match &entry.id {
                        Some(id) => source_matches(path.as_deref(), id),
                        None => false,
                    }
            });
            if let Some(index) = existing {
                let entry = &mut self.entries[index];
                entry.compiling = true;
                // Targets that were up to date don't end it. One already
                // rebuilt does: its artifact overtook this line, the two
                // streams being read apart.
                entry.done &= !entry.span.fresh;
                entry.span.start = at;
                entry.span.end = entry.span.end.max(at);
                entry.span.fresh = false;
                return;
            }
            // A path package's line names its folder; a git one's, its url.
            let dir = (path.as_deref())
                .filter(|path| !path.contains("://"))
                .map(PathBuf::from);
            self.entries.push(Entry {
                span: CrateSpan {
                    name: name.to_owned(),
                    version: version.to_owned(),
                    start: at,
                    end: at,
                    fresh: false,
                    local: dir.is_some(),
                    dir,
                    running: false,
                },
                timed: None,
                artifact: false,
                done: false,
                id: None,
                compiling: true,
                path,
                root: None,
            });
            return;
        }
        if let Some((is_error, text)) = diagnostic_header(&line) {
            self.open = None;
            if is_summary(text) {
                return;
            }
            if is_error {
                self.timeline.errors += 1;
            } else {
                self.timeline.warnings += 1;
            }
            self.timeline.messages.push(BuildMessage {
                package: String::new(),
                span: None,
                level: if is_error { "error" } else { "warning" }.to_owned(),
                file: None,
                line: None,
                column: None,
                rendered: line.into_owned(),
            });
            self.open = Some(self.timeline.messages.len() - 1);
            return;
        }
        if is_status(trimmed) {
            self.open = None;
            return;
        }
        let Some(open) = self.open else {
            return;
        };
        let message = &mut self.timeline.messages[open];
        if message.file.is_none()
            && let Some(location) = trimmed.strip_prefix("--> ")
        {
            let mut parts = location.rsplitn(3, ':');
            let column = parts.next().and_then(|n| n.parse().ok());
            let line_no = parts.next().and_then(|n| n.parse().ok());
            if let Some(file) = parts.next() {
                message.file = Some(file.to_owned());
                message.line = line_no;
                message.column = column;
            }
        }
        message.rendered.push('\n');
        message.rendered.push_str(&line);
    }

    /// The build has ended: returns the timeline.
    pub fn finish(mut self) -> BuildTimeline {
        let mut timeline = std::mem::take(&mut self.timeline);
        for message in &mut timeline.messages {
            message.rendered.truncate(message.rendered.trim_end().len());
        }
        timeline.spans = (self.entries.iter())
            .map(|entry| {
                let mut span = entry.finished();
                // A failed build cut this one short, perhaps after its build
                // script: it ends where it started, as one with no artifact.
                if !timeline.success && entry.compiling && !entry.done {
                    span.end = span.start;
                }
                span
            })
            .collect();
        self.attribute(&mut timeline.messages);
        timeline
    }

    /// The build so far, for a waterfall that grows as it runs: the
    /// timeline [`CargoParser::finish`] would return if the build ended
    /// now, but that a crate whose `Compiling` line has come and that has
    /// had no artifact since, but its build script's, is
    /// [`CrateSpan::running`] and ends at its latest artifact, and a
    /// diagnostic still being read may have more lines to come.
    pub fn snapshot(&self) -> BuildTimeline {
        let mut timeline = self.timeline.clone();
        timeline.spans = (self.entries.iter())
            .map(|entry| CrateSpan {
                running: entry.compiling && !entry.done,
                ..entry.finished()
            })
            .collect();
        self.attribute(&mut timeline.messages);
        timeline
    }

    /// Gives each message read from stderr, which names no package, the
    /// registry or git crate whose downloaded source has its file.
    fn attribute(&self, messages: &mut [BuildMessage]) {
        for message in messages.iter_mut().filter(|m| m.span.is_none()) {
            message.span = (message.file.as_deref()).and_then(|file| self.downloaded(file));
        }
    }

    /// The only entry whose source cargo downloaded `file` is in: the
    /// registry or git one whose folder, as cargo named it, holds the file.
    ///
    /// A crate that failed may have no record naming its folder. It's then
    /// found by its `Compiling` line: a registry one by the
    /// `…/registry/src/<index>/<name>-<version>/…` in the path, a git one by
    /// `…/git/checkouts/<repository>-<hash>/<revision>/…`, if it's the only
    /// such crate that could be in that checkout.
    fn downloaded(&self, file: &str) -> Option<usize> {
        let parts = components(file);
        let after = |first: &str, second: &str| {
            (parts.windows(2))
                .rposition(|pair| pair == [first, second])
                .map(|at| at + 2)
        };
        let only = |mut found: Vec<usize>| (found.len() == 1).then(|| found.remove(0));
        let entries = || self.entries.iter().enumerate();
        // The deepest folder holding the file is its package's.
        let holding: Vec<(usize, usize)> = entries()
            .filter(|(_, entry)| !entry.span.local)
            .filter_map(|(ix, entry)| Some((ix, entry.root.as_deref()?)))
            .filter(|(_, root)| is_inside(&parts, root))
            .map(|(ix, root)| (ix, root.len()))
            .collect();
        let deepest = holding.iter().map(|&(_, depth)| depth).max();
        let rooted: Vec<usize> = (holding.iter())
            .filter(|&&(_, depth)| Some(depth) == deepest)
            .map(|&(ix, _)| ix)
            .collect();
        let unrooted = || entries().filter(|(_, entry)| entry.root.is_none());

        let Some(at) = after("git", "checkouts") else {
            if !rooted.is_empty() {
                return only(rooted);
            }
            let folder = *parts.get(after("registry", "src")? + 1)?;
            let found = unrooted().filter(|(_, entry)| {
                let registry = match &entry.id {
                    Some(id) => source_matches(None, id),
                    None => entry.path.is_none(),
                };
                registry && folder == format!("{}-{}", entry.span.name, entry.span.version)
            });
            return only(found.map(|(ix, _)| ix).collect());
        };
        let [checkout, revision, ..] = parts[at..] else {
            return None;
        };
        let (repository, _hash) = checkout.rsplit_once('-')?;
        // The repositories known to be checked out in the file's
        // `<repository>-<hash>`: another one of the same name isn't there.
        let there: Vec<&str> = (self.entries.iter())
            .filter(|entry| {
                (entry.root.as_deref()).is_some_and(|root| is_inside(root, &parts[..=at]))
            })
            .filter_map(|entry| entry.id.as_deref().map(git_url))
            .collect();
        let unknown: Vec<usize> = unrooted()
            .filter(|(_, entry)| {
                (entry.path.as_deref()).is_some_and(|url| {
                    is_checkout_of(url, repository, revision)
                        && there.iter().all(|&known| known == git_url(url))
                })
            })
            .map(|(ix, _)| ix)
            .collect();
        match rooted.is_empty() {
            true => only(unknown),
            // One of unknown folder may be nested in the one that holds it.
            false if unknown.is_empty() => only(rooted),
            false => None,
        }
    }

    /// The entry of package `id`: the one already bound to it, else the
    /// first stderr `Compiling` line's that fits it, else a new one made at `at`.
    fn entry(&mut self, id: &str, at: Duration) -> usize {
        if let Some(&index) = self.by_id.get(id) {
            return index;
        }
        let (name, version) = split_package_id(id);
        let dir = path_package_dir(id);
        let local = dir.is_some();
        let placeholder = self.entries.iter().position(|entry| {
            entry.id.is_none()
                && entry.span.name == name
                && entry.span.version == version
                && source_matches(entry.path.as_deref(), id)
        });
        let index = placeholder.unwrap_or_else(|| {
            self.entries.push(Entry {
                span: CrateSpan {
                    name,
                    version,
                    start: at,
                    end: at,
                    fresh: true,
                    local,
                    dir: dir.clone(),
                    running: false,
                },
                timed: None,
                artifact: false,
                done: false,
                id: None,
                compiling: false,
                path: None,
                root: None,
            });
            self.entries.len() - 1
        });
        let entry = &mut self.entries[index];
        entry.id = Some(id.to_owned());
        entry.span.local = local;
        if dir.is_some() {
            entry.span.dir = dir;
        }
        self.by_id.insert(id.to_owned(), index);
        index
    }

    fn message(&mut self, message: &serde_json::Map<String, Value>, at: Duration) {
        let Some(diagnostic) = message.get("message") else {
            return;
        };
        let field = |key: &str| diagnostic.get(key).and_then(Value::as_str);
        let (Some(level), Some(rendered)) = (field("level"), field("rendered")) else {
            return;
        };
        let spans = diagnostic.get("spans").and_then(Value::as_array);
        let primary = spans.and_then(|spans| {
            spans
                .iter()
                .find(|span| span.get("is_primary").and_then(Value::as_bool) == Some(true))
        });
        let package = package_id(message).map(split_package_id);
        // Also so the crate starts no later than its first message: cargo
        // replays a cached crate's warnings, so a message says nothing
        // about freshness (its artifact does).
        let span = package_id(message).map(|id| {
            let index = self.entry(id, at);
            self.entries[index].locate(message);
            index
        });
        if primary.is_none() && is_summary(field("message").unwrap_or_default()) {
            return;
        }
        if level.starts_with("error") {
            self.timeline.errors += 1;
        } else if level == "warning" {
            self.timeline.warnings += 1;
        } else {
            return;
        }
        let number = |key: &str| {
            primary
                .and_then(|span| span.get(key))
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
        };
        self.timeline.messages.push(BuildMessage {
            package: package.map(|(name, _)| name).unwrap_or_default(),
            span,
            level: level.to_owned(),
            file: primary
                .and_then(|span| span.get("file_name"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            line: number("line_start"),
            column: number("column_start"),
            rendered: rendered.trim_end().to_owned(),
        });
    }
}

fn package_id(message: &serde_json::Map<String, Value>) -> Option<&str> {
    message.get("package_id").and_then(Value::as_str)
}

/// Whether a `compiler-artifact` is a build script's.
fn is_build_script(message: &serde_json::Map<String, Value>) -> bool {
    (message.get("target"))
        .and_then(|target| target.get("kind"))
        .and_then(Value::as_array)
        .is_some_and(|kinds| kinds.iter().any(|kind| kind == "custom-build"))
}

/// A path's parts, on either platform.
fn components(path: &str) -> Vec<&str> {
    path.split(['/', '\\']).collect()
}

/// Whether the path of `parts` is inside the folder of `folder`'s.
fn is_inside(parts: &[impl AsRef<str>], folder: &[impl AsRef<str>]) -> bool {
    parts.len() > folder.len()
        && (parts.iter().zip(folder)).all(|(part, name)| part.as_ref() == name.as_ref())
}

/// The repository's url in a git package id or `Compiling` line, without the
/// branch or commit.
fn git_url(source: &str) -> &str {
    let url = source.strip_prefix("git+").unwrap_or(source);
    let url = url.split(['?', '#']).next().unwrap_or(url);
    url.trim_end_matches('/')
}

/// Whether a git `Compiling` line's url, `…/repo.git?branch=x#1a2b3c4d`, is
/// what cargo checked out as `<repository>-<hash>/<revision>`.
fn is_checkout_of(url: &str, repository: &str, revision: &str) -> bool {
    let Some((url, commit)) = url.rsplit_once('#') else {
        return false;
    };
    let url = git_url(url);
    let name = url.rsplit('/').next().unwrap_or(url);
    let name = name.strip_suffix(".git").unwrap_or(name);
    url.contains("://")
        && name.eq_ignore_ascii_case(repository)
        && !revision.is_empty()
        && (commit.starts_with(revision) || revision.starts_with(commit))
}

/// Whether a `Compiling` line's parenthesised source (a path, a git url, or
/// nothing for a registry crate) is that of package `id`.
fn source_matches(source: Option<&str>, id: &str) -> bool {
    let url = id.split('#').next().unwrap_or(id);
    match source {
        Some(path) => match url.strip_prefix("path+file://") {
            Some(url_path) => percent_decode(url_path) == path,
            None => url.contains(path.split('#').next().unwrap_or(path)),
        },
        None => id.starts_with("registry+") || id.starts_with("sparse+"),
    }
}

/// A path package's folder, from its id (`path+file:///dir/x#0.1.5`): none
/// for a registry or git one.
fn path_package_dir(id: &str) -> Option<PathBuf> {
    let url = id.split('#').next().unwrap_or(id);
    let path = percent_decode(url.strip_prefix("path+file://")?);
    // A Windows url's path: `/C:/dir`.
    let path = match path.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &path[1..],
        _ => &path,
    };
    Some(PathBuf::from(path))
}

/// `text` with its `%20`-style escapes decoded, as in a `file://` url's path.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A cargo status line (`   Finished dev profile …`): its verb, then text.
/// A diagnostic's lines never start with one of these.
fn is_status(trimmed: &str) -> bool {
    const VERBS: &[&str] = &[
        "Adding",
        "Blocking",
        "Building",
        "Checking",
        "Compiled",
        "Compiling",
        "Dirty",
        "Documenting",
        "Downloaded",
        "Downloading",
        "Finished",
        "Fixed",
        "Fresh",
        "Generated",
        "Installing",
        "Locking",
        "Packaging",
        "Removing",
        "Running",
        "Updating",
        "Uploading",
        "Verifying",
    ];
    trimmed
        .split_once(' ')
        .is_some_and(|(verb, _)| VERBS.contains(&verb))
}

/// A diagnostic's first line, `warning: text` or `error[E0308]: text`: whether
/// it is an error, and the text.
fn diagnostic_header(line: &str) -> Option<(bool, &str)> {
    if line.starts_with(' ') {
        return None;
    }
    let (level, text) = line.split_once(':')?;
    let is_error = level == "error" || (level.starts_with("error[") && level.ends_with(']'));
    (is_error || level == "warning").then(|| (is_error, text.trim()))
}

/// The lines rustc and cargo print after a crate's diagnostics, which count
/// nothing: "aborting due to 1 previous error", "2 warnings emitted", "`a`
/// (lib) generated 2 warnings (run `cargo fix …` to apply 1 suggestion)" and
/// "could not compile `a` (lib) due to 1 previous error".
fn is_summary(text: &str) -> bool {
    let words: Vec<_> = text.split_whitespace().collect();
    let counted = |word: &str| matches!(word, "warning" | "warnings" | "error" | "errors");
    text.starts_with("aborting due to ")
        || text.starts_with("could not compile `")
        || matches!(words[..], [n, what, "emitted"] if n.parse::<u32>().is_ok() && counted(what))
        || (text.starts_with('`')
            && matches!(words.iter().position(|&w| w == "generated"),
                Some(at) if words.get(at + 1).is_some_and(|n| n.parse::<u32>().is_ok())
                    && words.get(at + 2).is_some_and(|&w| counted(w))))
}

/// A package id's name and version. Cargo has written them as
/// `registry+https://…#serde_json@1.0.151`, `path+file:///dir/fe-runlog#0.1.5`
/// (the name is the directory's) and `path+file:///dir/x#name@0.1.5`.
fn split_package_id(id: &str) -> (String, String) {
    let (url, fragment) = id.split_once('#').unwrap_or((id, ""));
    match fragment.split_once('@') {
        Some((name, version)) => (name.to_owned(), version.to_owned()),
        None => {
            let from_url = url.rsplit('/').next().unwrap_or_default();
            (from_url.to_owned(), fragment.to_owned())
        }
    }
}
