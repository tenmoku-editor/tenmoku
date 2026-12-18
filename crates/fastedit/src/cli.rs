//! The `tenmoku` command line: flags, and paths with an optional
//! `:line[:column]`, made absolute against the working directory, or remote
//! folders' `ssh://` locations, taken as they are
//! (docs/decisions/j8wvgszah0-remote-development.md § 6).
//!
//! `--diff <left> <right>` (`-d`), as VS Code's `code --diff`, compares two
//! existing local files, or two folders, instead, `left` read-only
//! ([`fe_workbench::Workbench::open_compare`]): its paths take no position,
//! and anything else, a folder with a file included, is an error ([`DiffError`]).

use fe_config::recent::{LocationError, ProjectLocation};
use kiln_l10n::{tr, verbatim};
use std::{
    ffi::{OsStr, OsString},
    io::Write,
    path::{Path, PathBuf},
};

// Declared here because main.rs belongs to another task. Test builds get the
// catalogue from theme.rs instead: the integration tests that include
// theme.rs (and not main.rs) need it, and two copies would register twice.
#[cfg(not(test))]
#[path = "l10n.rs"]
pub(crate) mod l10n;

/// A path to open, and where, 1-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    /// A local path, or a remote location's `ssh://` text, which no
    /// absolute local path can be ([`Target::remote`]).
    pub(crate) path: PathBuf,
    pub(crate) line: Option<u32>,
    pub(crate) col: Option<u32>,
}

impl Target {
    /// Whether the target is a remote location, parsing or not.
    pub(crate) fn is_remote(&self) -> bool {
        ProjectLocation::is_remote_text(self.path.as_os_str())
    }

    /// The remote location the target names, or why its `ssh://` text
    /// isn't one; `None` for a local path.
    pub(crate) fn remote(&self) -> Option<Result<ProjectLocation, LocationError>> {
        self.is_remote().then(|| {
            let text = self.path.to_str().ok_or(LocationError::Unescaped)?;
            ProjectLocation::parse(text)
        })
    }

    /// Why the target, `ssh://` text, can't be opened: it isn't a location.
    /// `None` for a local path, or a location, which opens in a window of
    /// its own ([`fe_workbench::open_remote`]).
    pub(crate) fn remote_error(&self) -> Option<String> {
        match self.remote()? {
            Ok(_) => None,
            Err(error) => Some(error.to_string()),
        }
    }
}

/// Says on `out` which of `targets` are `ssh://` text that isn't a location
/// ([`Target::remote_error`]): what the launching process prints, on its
/// own stderr, before it hands the launch over or runs it.
pub(crate) fn report_remote(targets: &[Target], out: &mut dyn Write) {
    for target in targets {
        if let Some(error) = target.remote_error() {
            let text = target.path.display();
            writeln!(out, "{}: {}: {}", verbatim!("tenmoku"), text, error).ok();
        }
    }
}

/// A parsed command line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Cli {
    pub(crate) perf: bool,
    pub(crate) new_window: bool,
    pub(crate) wait: bool,
    pub(crate) targets: Vec<Target>,
    /// `--diff`'s two files, absolute, the left first; `targets` is empty
    /// then.
    pub(crate) diff: Option<[PathBuf; 2]>,
}

/// `--perf`'s own options, each a path made absolute: the budgets to check
/// its numbers against, and where to write them as JSON.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PerfOptions {
    pub(crate) budgets: Option<PathBuf>,
    pub(crate) json: Option<PathBuf>,
}

/// The flags [`PerfOptions`] holds, each taking a path.
const PERF_OPTIONS: [&str; 2] = ["--budgets", "--json"];

/// A command line that ends the process instead of launching.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CliError {
    Help,
    Version,
    UnknownFlag(String),
    /// This flag, which takes a path, without one.
    MissingValue(String),
    /// This flag, one of `--perf`'s own, without `--perf`.
    PerfOnly(String),
    /// `--wait` with this remote target, whose tab's close can't be waited
    /// on yet (T2260).
    WaitOnRemote(String),
    /// `--diff` without two existing local files.
    Diff(DiffError),
}

/// Why `--diff`'s paths can't be compared.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DiffError {
    /// This many paths, not two.
    Count(usize),
    /// This path, as given, is a remote location's `ssh://` text.
    Remote(String),
    /// Nothing is at this path.
    Missing(PathBuf),
    /// This path is a folder.
    Folder(PathBuf),
    /// This path is neither a file nor a folder: a FIFO, a device or a
    /// socket, which a read could block on or never finish.
    Special(PathBuf),
}

impl DiffError {
    /// What's said, without the `tenmoku:` prefix.
    fn message(&self) -> kiln_l10n::SharedString {
        let shown = |path: &Path| path.display().to_string();
        match self {
            DiffError::Count(count) => tr!("fastedit-cli-diff-count", count = *count as i64),
            DiffError::Remote(text) => tr!("fastedit-cli-diff-remote", path = text.as_str()),
            DiffError::Missing(path) => tr!("fastedit-cli-diff-missing", path = shown(path)),
            DiffError::Folder(path) => tr!("fastedit-cli-diff-folder", path = shown(path)),
            DiffError::Special(path) => tr!("fastedit-cli-diff-special", path = shown(path)),
        }
    }
}

/// The catalogue for the system's languages, built here rather than waited
/// for: main warms it on a thread, which may not have set the locale yet.
fn system_locale() {
    kiln_l10n::set_locales(&kiln_platform::locale::preferred());
}

/// `--help`'s text, which ends in a newline.
fn usage() -> String {
    format!("{}\n", plain(tr!("fastedit-cli-usage")))
}

/// `message` for a terminal, which may draw bidi isolation marks as boxes.
fn plain(message: kiln_l10n::SharedString) -> String {
    kiln_l10n::strip_isolates(&message).into_owned()
}

impl CliError {
    /// The process's exit code.
    pub(crate) fn exit_code(&self) -> i32 {
        match self {
            CliError::Help | CliError::Version => 0,
            CliError::Diff(_) => 1,
            CliError::UnknownFlag(_)
            | CliError::MissingValue(_)
            | CliError::PerfOnly(_)
            | CliError::WaitOnRemote(_) => 2,
        }
    }

    /// What to print: help and the version on stdout, an error on stderr.
    pub(crate) fn text(&self) -> String {
        match self {
            CliError::Help => {
                system_locale();
                usage()
            }
            CliError::Version => {
                format!("{} {}\n", verbatim!("tenmoku"), env!("CARGO_PKG_VERSION"))
            }
            CliError::UnknownFlag(flag) => {
                system_locale();
                format!(
                    "{}: {}\n\n{}",
                    verbatim!("tenmoku"),
                    plain(tr!("fastedit-cli-unknown-flag", flag = flag.as_str())),
                    usage(),
                )
            }
            CliError::MissingValue(flag) => {
                system_locale();
                let message = tr!("fastedit-cli-missing-value", flag = flag.as_str());
                format!("{}: {}\n", verbatim!("tenmoku"), plain(message))
            }
            CliError::PerfOnly(flag) => {
                system_locale();
                let message = tr!("fastedit-cli-perf-only", flag = flag.as_str());
                format!("{}: {}\n", verbatim!("tenmoku"), plain(message))
            }
            CliError::WaitOnRemote(target) => {
                system_locale();
                let refusal = fe_workbench::remote_wait_refusal(target);
                format!("{}: {}\n", verbatim!("tenmoku"), plain(refusal))
            }
            CliError::Diff(error) => {
                system_locale();
                format!("{}: {}\n", verbatim!("tenmoku"), plain(error.message()))
            }
        }
    }

    pub(crate) fn print(&self) {
        match self {
            CliError::Help | CliError::Version => print!("{}", self.text()),
            CliError::UnknownFlag(_)
            | CliError::MissingValue(_)
            | CliError::PerfOnly(_)
            | CliError::WaitOnRemote(_)
            | CliError::Diff(_) => eprint!("{}", self.text()),
        }
    }
}

/// What the targets launch: the project root and the files, in order.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) root: Option<PathBuf>,
    pub(crate) files: Vec<Target>,
}

impl Cli {
    /// The remote locations among the targets, in order, each of which
    /// opens in a window of its own ([`fe_workbench::open_remote`]); `ssh://`
    /// text that isn't one is left out ([`report_remote`]).
    pub(crate) fn remote_locations(&self) -> Vec<ProjectLocation> {
        (self.targets.iter())
            .filter_map(|target| target.remote()?.ok())
            .collect()
    }

    /// The first folder is the root, and any other is left out; everything
    /// else is a file, a missing path being a new one. With only files, the
    /// root is the first one's parent. A remote location is left out too:
    /// it opens in a window of its own ([`Cli::remote_locations`]), or, not
    /// being one, the launching process said so ([`report_remote`]).
    /// With `--diff`, the root is the right file's folder, as a launch on that
    /// file would have it, and there's no file to open: the compare opens there.
    pub(crate) fn plan(self) -> Plan {
        if let Some([_, right]) = &self.diff {
            // A file or a folder alike: the root is its parent.
            let root = right.parent().map(Path::to_owned);
            return Plan {
                root,
                files: Vec::new(),
            };
        }
        let mut root = None;
        let mut files = Vec::new();
        for target in self.targets {
            if target.is_remote() {
                if let Some(error) = target.remote_error() {
                    log::warn!(target: "fastedit", "not opening {}: {error}", target.path.display());
                }
            } else if !target.path.is_dir() {
                files.push(target);
            } else if root.is_none() {
                root = Some(target.path);
            } else {
                log::warn!(target: "fastedit", "not opening {}: the first folder is the root", target.path.display());
            }
        }
        let root = root.or_else(|| {
            let first = files.first()?;
            first.path.parent().map(Path::to_owned)
        });
        Plan { root, files }
    }
}

/// Parses `args`, without the program's name, against the working directory.
/// The app takes `--perf`'s own options too, with [`parse_with_perf`]; this
/// is the integration tests' (`tests/location_handoff.rs`).
#[allow(dead_code)]
pub(crate) fn parse(args: Vec<OsString>) -> Result<Cli, CliError> {
    parse_with_perf(args).map(|(cli, _)| cli)
}

/// [`parse`], and `--perf`'s own options.
pub(crate) fn parse_with_perf(args: Vec<OsString>) -> Result<(Cli, PerfOptions), CliError> {
    parse_with_perf_in(args, &std::env::current_dir().unwrap_or_default())
}

/// [`parse_with_perf`], with `cwd` the working directory.
pub(crate) fn parse_with_perf_in(
    args: Vec<OsString>,
    cwd: &Path,
) -> Result<(Cli, PerfOptions), CliError> {
    let (args, options) = take_perf_options(args, cwd)?;
    let cli = parse_in(args, cwd)?;
    if !cli.perf {
        let given = [("--budgets", &options.budgets), ("--json", &options.json)];
        if let Some((flag, _)) = given.iter().find(|(_, path)| path.is_some()) {
            return Err(CliError::PerfOnly((*flag).to_owned()));
        }
    }
    Ok((cli, options))
}

/// Takes [`PERF_OPTIONS`] out of `args`, before any `--`, each as
/// `--flag path` or `--flag=path`; a repeat replaces the one before.
fn take_perf_options(
    args: Vec<OsString>,
    cwd: &Path,
) -> Result<(Vec<OsString>, PerfOptions), CliError> {
    let mut options = PerfOptions::default();
    let mut rest = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            rest.push(arg);
            rest.extend(args);
            break;
        }
        let Some((flag, inline)) = perf_option(&arg) else {
            rest.push(arg);
            continue;
        };
        let missing = || CliError::MissingValue(flag.to_owned());
        let path = match inline {
            Some(path) => path,
            None => args
                .next()
                .filter(|path| path != "--")
                .ok_or_else(missing)?,
        };
        if path.is_empty() {
            return Err(missing());
        }
        let path = Some(absolute(&path, cwd));
        match flag {
            "--budgets" => options.budgets = path,
            _ => options.json = path,
        }
    }
    Ok((rest, options))
}

/// Which of [`PERF_OPTIONS`] `arg` is, and its `=path`, if it has one.
fn perf_option(arg: &OsStr) -> Option<(&'static str, Option<OsString>)> {
    let bytes = arg.as_encoded_bytes();
    PERF_OPTIONS.into_iter().find_map(|flag| {
        match bytes.strip_prefix(flag.as_bytes())? {
            [] => Some((flag, None)),
            // SAFETY: split just after an ASCII `=`, from an `OsStr`'s own
            // bytes, which is a boundary `from_encoded_bytes_unchecked`
            // allows.
            [b'=', path @ ..] => Some((
                flag,
                Some(unsafe { OsStr::from_encoded_bytes_unchecked(path) }.to_owned()),
            )),
            _ => None,
        }
    })
}

/// The command line without `--perf`'s own options, with `cwd` the working
/// directory.
fn parse_in(mut args: Vec<OsString>, cwd: &Path) -> Result<Cli, CliError> {
    // pico-args has no notion of `--`: what follows it is never looked at.
    let literal = match args.iter().position(|arg| arg == "--") {
        Some(at) => {
            let literal = args.split_off(at + 1);
            args.pop();
            literal
        }
        None => Vec::new(),
    };
    let mut args = pico_args::Arguments::from_vec(args);
    if flag(&mut args, ["-h", "--help"]) {
        return Err(CliError::Help);
    }
    if flag(&mut args, ["-V", "--version"]) {
        return Err(CliError::Version);
    }
    let perf = flag(&mut args, "--perf");
    let new_window = flag(&mut args, "--new-window");
    let wait = flag(&mut args, "--wait");
    let diff = flag(&mut args, ["-d", "--diff"]);
    let paths = args.finish();
    // A lone `-` is no flag, here a file of that name.
    let unknown = paths
        .iter()
        .find(|arg| arg.as_encoded_bytes().starts_with(b"-") && arg.len() > 1);
    if let Some(unknown) = unknown {
        return Err(CliError::UnknownFlag(
            unknown.to_string_lossy().into_owned(),
        ));
    }
    if diff {
        let paths: Vec<&OsString> = paths.iter().chain(&literal).collect();
        return Ok(Cli {
            perf,
            new_window,
            wait,
            targets: Vec::new(),
            diff: Some(diff_files(&paths, cwd).map_err(CliError::Diff)?),
        });
    }
    let targets: Vec<Target> = (paths.iter().chain(&literal))
        .map(|arg| target(arg, cwd))
        .collect();
    if wait && let Some(remote) = targets.iter().find(|target| target.is_remote()) {
        let text = remote.path.to_string_lossy().into_owned();
        return Err(CliError::WaitOnRemote(text));
    }
    Ok(Cli {
        perf,
        new_window,
        wait,
        targets,
        diff: None,
    })
}

/// `--diff`'s `paths`, made absolute against `cwd`, if they're two existing
/// local regular files or two folders, or links to them.
fn diff_files(paths: &[&OsString], cwd: &Path) -> Result<[PathBuf; 2], DiffError> {
    let [left, right] = paths[..] else {
        return Err(DiffError::Count(paths.len()));
    };
    let kind = |arg: &OsString| {
        if ProjectLocation::is_remote_text(arg) {
            return Err(DiffError::Remote(arg.to_string_lossy().into_owned()));
        }
        let path = absolute(arg, cwd);
        match path.metadata() {
            Ok(meta) if meta.is_file() => Ok((path, false)),
            Ok(meta) if meta.is_dir() => Ok((path, true)),
            Ok(_) => Err(DiffError::Special(path)),
            Err(_) => Err(DiffError::Missing(path)),
        }
    };
    let (left, left_dir) = kind(left)?;
    let (right, right_dir) = kind(right)?;
    // Two files or two folders; a folder with a file is neither.
    if left_dir != right_dir {
        return Err(DiffError::Folder(if left_dir { left } else { right }));
    }
    Ok([left, right])
}

/// Whether `keys` was given; each `contains` takes only one of a repeat.
fn flag(args: &mut pico_args::Arguments, keys: impl Into<pico_args::Keys> + Copy) -> bool {
    let mut given = false;
    while args.contains(keys) {
        given = true;
    }
    given
}

/// `arg` as a path and position, or, starting `ssh://`, a remote location
/// as it is, never a local path. The whole string wins if it exists, then
/// the string less its last `:number` (a file `a:1` at `a:1:2`). Otherwise
/// up to two such suffixes are the position, of a file that may be new.
/// Anything else after a colon is part of the name.
fn target(arg: &OsStr, cwd: &Path) -> Target {
    let at = |path: &OsStr, line, col| Target {
        path: absolute(path, cwd),
        line,
        col,
    };
    if ProjectLocation::is_remote_text(arg) {
        return Target {
            path: PathBuf::from(arg),
            line: None,
            col: None,
        };
    }
    let exists = |path: &OsStr| absolute(path, cwd).symlink_metadata().is_ok();
    if exists(arg) {
        return at(arg, None, None);
    }
    let Some((rest, last)) = number_suffix(arg) else {
        return at(arg, None, None);
    };
    match number_suffix(rest).filter(|_| !exists(rest)) {
        Some((path, line)) => at(path, Some(line), Some(last)),
        None => at(rest, Some(last), None),
    }
}

/// `arg` split at a final `:number`, where there's something before it. The
/// number is 1 or more, 0 clamping up and one too big to hold down.
fn number_suffix(arg: &OsStr) -> Option<(&OsStr, u32)> {
    let bytes = arg.as_encoded_bytes();
    let colon = bytes.iter().rposition(|byte| *byte == b':')?;
    let digits = std::str::from_utf8(&bytes[colon + 1..]).ok()?;
    if colon == 0 || digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    // SAFETY: split just before an ASCII `:`, from an `OsStr`'s own bytes,
    // which is a boundary `from_encoded_bytes_unchecked` allows.
    let rest = unsafe { OsStr::from_encoded_bytes_unchecked(&bytes[..colon]) };
    Some((rest, digits.parse().unwrap_or(u32::MAX).max(1)))
}

/// `path` against `cwd`, tidied as [`std::path::absolute`] does: no symlink
/// is resolved, so a tab shows the path as given.
fn absolute(path: &OsStr, cwd: &Path) -> PathBuf {
    let joined = cwd.join(path);
    std::path::absolute(&joined).unwrap_or(joined)
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "cli_diff_tests.rs"]
mod diff_tests;

#[cfg(test)]
#[path = "cli_diff_folders_tests.rs"]
mod diff_folders_tests;
