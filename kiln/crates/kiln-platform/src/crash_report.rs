// SPDX-License-Identifier: Apache-2.0

//! Crash and hang reports: what a panic or a stalled main thread leaves
//! behind for the user to send. Nothing here sends anything anywhere.
//!
//! - [`install_panic_hook`] chains a panic hook to the one before it, which
//!   writes `<time>-panic.toml` to a [`CrashReports`] folder: the version,
//!   OS and arch, the thread if it's the main one, the message as one of
//!   [`STD_MESSAGES`], the location, a backtrace, the uptime and the last
//!   [`RECENT_COMMANDS`] command ids [`record_commands`] saw. A
//!   panic raised again where one was reported this run rewrites that
//!   report, unless it has been seen, with its own details and the count.
//! - [`HangWatchdog`], on a thread of its own, writes `<time>-hang.toml`
//!   once the main thread's [`Heartbeat`] is [`HANG_AFTER`] stale while it
//!   is [watching](Heartbeat::set_watching), and updates it with the total
//!   duration when the heartbeat resumes. The main thread's own stack isn't
//!   captured: no platform here lets another thread take it safely, so it
//!   is left out. [`watch_main_thread`] drives both from a GPUI app, with
//!   [`watch_window_activation`] for each window and [`beat`] for each
//!   frame.
//!
//! # What a report holds
//!
//! Command ids, never their arguments, which can hold text, and nothing
//! read from files. A panic's payload, formatted or a `&'static str`, and
//! a thread's name can hold anything, so none of their text is copied: the
//! message is the standard library message it matches, from
//! [`STD_MESSAGES`], with its numbers left out, or else [`WITHHELD`]; the
//! thread is `main` for the main thread and otherwise left out. Source
//! paths, in the location and the backtrace, are the build's, never the
//! user's files, and read from their crate's folder
//! (`gpui-0.3.9/src/app.rs`) or as the build gave them, relative to the
//! workspace. The home folder, anywhere left in a report, reads `~`.
//!
//! # The folder
//!
//! At most [`KEPT_REPORTS`] are kept, the oldest removed as a new one is
//! written; [`CrashReports::unseen`] and [`CrashReports::mark_seen`] are
//! for offering them to the user. A report is named for the time it was
//! written and, after the first that millisecond, a sequence number; a
//! name, seen or not, is never reused, and a file appears only whole. A
//! lock file in the folder, `.lock`, has one writer, reader or marker at a
//! time change it, across threads and processes.

use std::{
    collections::VecDeque,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError, TryLockError,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use gpui::{App, Context, Global, Window};
// Reports are files for the user to send and a developer to read, in no
// language of the app's: their keys and text are never translated.
use kiln_l10n::verbatim;

/// How many reports a folder keeps, seen or not.
pub const KEPT_REPORTS: usize = 20;

/// How many of the latest command ids a report holds.
pub const RECENT_COMMANDS: usize = 50;

/// How stale the main thread's heartbeat gets before it's a hang.
pub const HANG_AFTER: Duration = Duration::from_millis(500);

/// The standard library's panic messages a report may hold, with their
/// numbers left out: a panic's message is one of these, read from the
/// list, never the payload, or [`WITHHELD`]. Those ending in `:` are the
/// start of a message whose rest is a value's text, which is left out.
pub const STD_MESSAGES: &[&str] = &[
    verbatim!("called `Option::unwrap()` on a `None` value"),
    verbatim!("called `Result::unwrap()` on an `Err` value:"),
    verbatim!("called `Result::unwrap_err()` on an `Ok` value:"),
    verbatim!("index out of bounds: the len is but the index is"),
    verbatim!("range start index out of range for slice of length"),
    verbatim!("range end index out of range for slice of length"),
    verbatim!("slice index starts at but ends at"),
    verbatim!("attempted to index slice from after maximum usize"),
    verbatim!("attempted to index slice up to maximum usize"),
    verbatim!("byte index is not a char boundary;"),
    verbatim!("byte index is out of bounds of"),
    verbatim!("attempt to add with overflow"),
    verbatim!("attempt to subtract with overflow"),
    verbatim!("attempt to multiply with overflow"),
    verbatim!("attempt to divide with overflow"),
    verbatim!("attempt to calculate the remainder with overflow"),
    verbatim!("attempt to negate with overflow"),
    verbatim!("attempt to shift left with overflow"),
    verbatim!("attempt to shift right with overflow"),
    verbatim!("attempt to divide by zero"),
    verbatim!("attempt to calculate the remainder with a divisor of zero"),
    verbatim!("capacity overflow"),
    verbatim!("already borrowed:"),
    verbatim!("already mutably borrowed:"),
    verbatim!("explicit panic"),
    verbatim!("not implemented"),
    verbatim!("not yet implemented"),
    verbatim!("internal error: entered unreachable code"),
    verbatim!("assertion failed:"),
    verbatim!("assertion `left == right` failed"),
    verbatim!("assertion `left != right` failed"),
];

/// A report's message for a panic whose message isn't one of
/// [`STD_MESSAGES`].
pub const WITHHELD: &str = verbatim!("withheld: not a standard library panic message");

/// How often an open hang's report is rewritten with its duration so far,
/// for an app that's killed before it resumes.
const HANG_UPDATE: Duration = Duration::from_secs(1);

/// How often the watchdog thread looks at the heartbeat.
const WATCHDOG_POLL: Duration = Duration::from_millis(100);

/// How often [`watch_main_thread`]'s task beats while a window of the app
/// is active, and while none is.
const BEAT: Duration = Duration::from_millis(100);
const IDLE_BEAT: Duration = Duration::from_secs(1);

/// How long a new report waits for the folder's lock, without which it
/// isn't written (as when the panic is in a write holding it); how long an
/// update waits before it's left to the next poll; and how long
/// [`CrashReports::mark_seen`] waits. Nothing changes the folder without
/// the lock.
const WRITE_WAIT: Duration = Duration::from_secs(1);
const UPDATE_WAIT: Duration = Duration::from_millis(50);
const MARK_WAIT: Duration = Duration::from_secs(2);

/// What a report is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportKind {
    Panic,
    Hang,
}

impl ReportKind {
    fn name(self) -> &'static str {
        match self {
            Self::Panic => "panic",
            Self::Hang => "hang",
        }
    }
}

/// A report in a [`CrashReports`] folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub path: PathBuf,
    pub kind: ReportKind,
    /// Whether [`CrashReports::mark_seen`] marked it.
    pub seen: bool,
    /// When it was written, as its name gives it, and its place among
    /// those written that millisecond.
    stamp: String,
    sequence: u64,
}

/// How long a [`file_stamp`] is: `2026-12-04T10-15-02.123Z`.
const STAMP_LEN: usize = 24;

impl Report {
    /// Reads the folder's file `name`, if it's a report:
    /// `<stamp>[-<sequence>]-<kind>[.seen].toml`.
    fn of(dir: &Path, name: &str) -> Option<Self> {
        let stem = name.strip_suffix(".toml")?;
        let (stem, seen) = match stem.strip_suffix(".seen") {
            Some(stem) => (stem, true),
            None => (stem, false),
        };
        let (rest, kind) = match stem.strip_suffix("-panic") {
            Some(rest) => (rest, ReportKind::Panic),
            None => (stem.strip_suffix("-hang")?, ReportKind::Hang),
        };
        let (stamp, sequence) = match rest
            .get(STAMP_LEN..)
            .and_then(|tail| tail.strip_prefix('-'))
            .and_then(|tail| tail.parse().ok())
        {
            Some(sequence) => (&rest[..STAMP_LEN], sequence),
            None => (rest, 0),
        };
        Some(Self {
            path: dir.join(name),
            kind,
            seen,
            stamp: stamp.to_owned(),
            sequence,
        })
    }

    /// The file's name, which starts with the time it was written.
    fn name(&self) -> &str {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
    }

    /// The report's text.
    pub fn text(&self) -> io::Result<String> {
        fs::read_to_string(&self.path)
    }

    /// Oldest first: by the time in its name, then its sequence.
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        (self.stamp.as_str(), self.sequence, self.name()).cmp(&(
            other.stamp.as_str(),
            other.sequence,
            other.name(),
        ))
    }
}

/// The name of the report of `kind` written at `stamp`, `sequence`th that
/// millisecond.
fn report_name(stamp: &str, sequence: u64, kind: ReportKind) -> String {
    if sequence == 0 {
        format!(verbatim!("{}-{}.toml"), stamp, kind.name())
    } else {
        format!(verbatim!("{}-{}-{}.toml"), stamp, sequence, kind.name())
    }
}

/// `path`, a report's, as it reads once marked seen.
fn seen_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let stem = name.strip_suffix(".toml").unwrap_or(name);
    path.with_file_name(format!(verbatim!("{}.seen.toml"), stem))
}

/// A folder of crash and hang reports, and what each report says of the
/// app writing it.
#[derive(Clone, Debug)]
pub struct CrashReports {
    dir: PathBuf,
    version: Arc<str>,
    home: Option<PathBuf>,
}

impl CrashReports {
    /// Reports in `dir`, made when needed, from version `version` of the
    /// app, with the user's home folder read `~`.
    pub fn new(dir: impl Into<PathBuf>, version: impl Into<String>) -> Self {
        Self {
            dir: dir.into(),
            version: version.into().into(),
            home: std::env::home_dir().filter(|home| home.parent().is_some()),
        }
    }

    /// The same, with `home` read `~` in place of the user's home folder.
    pub fn with_home(mut self, home: Option<PathBuf>) -> Self {
        self.home = home;
        self
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Every report in the folder, oldest first.
    pub fn list(&self) -> Vec<Report> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut reports: Vec<Report> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name();
                Report::of(&self.dir, name.to_str()?)
            })
            .collect();
        reports.sort_by(Report::order);
        reports
    }

    /// The reports not yet marked seen, oldest first.
    pub fn unseen(&self) -> Vec<Report> {
        let mut reports = self.list();
        reports.retain(|report| !report.seen);
        reports
    }

    /// Marks `report` seen, so [`CrashReports::unseen`] leaves it out, and
    /// returns it as it now is. It's still kept, and counts toward
    /// [`KEPT_REPORTS`]; a hang still open goes on updating it.
    pub fn mark_seen(&self, report: &Report) -> io::Result<Report> {
        if report.seen {
            return Ok(report.clone());
        }
        let _lock = self.lock(MARK_WAIT).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                verbatim!("the crash reports folder is locked"),
            )
        })?;
        let seen = seen_path(&report.path);
        // Every change to the folder holds the lock, so the name checked
        // free is still free for the rename.
        if seen.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                verbatim!("the report's seen name is taken"),
            ));
        }
        fs::rename(&report.path, &seen)?;
        Ok(Report {
            path: seen,
            seen: true,
            ..report.clone()
        })
    }

    /// The folder's lock, waiting up to `wait` for it: held, it's this
    /// thread's alone, against every other thread and process. `None`
    /// when it can't be had.
    fn lock(&self, wait: Duration) -> Option<fs::File> {
        fs::create_dir_all(&self.dir).ok()?;
        let file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(self.dir.join(".lock"))
            .ok()?;
        let until = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Some(file),
                Err(fs::TryLockError::WouldBlock) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => return None,
            }
        }
    }

    /// Writes a new report of `kind` at the time `at`, and removes the
    /// oldest past [`KEPT_REPORTS`].
    /// Without the folder's lock it writes nothing, so naming, marking seen
    /// and pruning never race.
    fn write(&self, kind: ReportKind, at: SystemTime, text: &str) -> io::Result<PathBuf> {
        #[cfg(test)]
        if tests::FAILING_WRITES.with(|left| left.replace(left.get().saturating_sub(1))) > 0 {
            return Err(io::Error::other(verbatim!("a write failed by a test")));
        }
        let Some(_lock) = self.lock(WRITE_WAIT) else {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                verbatim!("the crash reports folder is locked"),
            ));
        };
        fs::create_dir_all(&self.dir)?;
        let stamp = file_stamp(at);
        // After every report of the millisecond, seen or not, so a name is
        // never reused and the order is the order written.
        let mut sequence = self
            .list()
            .iter()
            .filter(|report| report.stamp == stamp)
            .map(|report| report.sequence + 1)
            .max()
            .unwrap_or(0);
        let path = loop {
            let path = self.dir.join(report_name(&stamp, sequence, kind));
            sequence += 1;
            if !path.exists() && !seen_path(&path).exists() {
                break path;
            }
        };
        // Whole when it appears: written beside it, then renamed.
        let temp = self.temp_file(text)?;
        if let Err(error) = fs::rename(&temp, &path) {
            fs::remove_file(&temp).ok();
            return Err(error);
        }
        self.prune();
        Ok(path)
    }

    /// Rewrites the report at `path` with `text`, or, with `seen_too`, the
    /// same report marked seen since: the path written, or `None` if the
    /// report is gone. Errs if the folder's lock can't be had in time.
    fn rewrite(&self, path: &Path, text: &str, seen_too: bool) -> io::Result<Option<PathBuf>> {
        let Some(_lock) = self.lock(UPDATE_WAIT) else {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                verbatim!("the crash reports folder is locked"),
            ));
        };
        let seen = seen_path(path);
        let path = if path.exists() {
            path.to_path_buf()
        } else if seen_too && seen.exists() {
            seen
        } else {
            return Ok(None);
        };
        let temp = self.temp_file(text)?;
        if let Err(error) = fs::rename(&temp, &path) {
            fs::remove_file(&temp).ok();
            return Err(error);
        }
        Ok(Some(path))
    }

    /// A file in the folder, named for this process and write alone, that
    /// holds `text` whole.
    fn temp_file(&self, text: &str) -> io::Result<PathBuf> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temp = self.dir.join(format!(
            verbatim!(".{}-{}.tmp"),
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&temp, text)?;
        Ok(temp)
    }

    /// Removes the oldest reports past [`KEPT_REPORTS`].
    fn prune(&self) {
        let reports = self.list();
        let excess = reports.len().saturating_sub(KEPT_REPORTS);
        for report in &reports[..excess] {
            if let Err(error) = fs::remove_file(&report.path) {
                log::debug!("crash reports: removing {}: {error}", report.name());
            }
        }
    }

    /// `text` with the home folder read `~`.
    fn scrub(&self, text: &str) -> String {
        match self.home.as_deref().and_then(Path::to_str) {
            Some(home) => tilde(text, home.trim_end_matches(['/', '\\'])),
            None => text.to_owned(),
        }
    }

    /// The lines every report starts with.
    fn head(&self, kind: ReportKind, at: SystemTime) -> String {
        let mut out = String::new();
        line(&mut out, "kind", kind.name());
        line(&mut out, "version", &self.version);
        line(&mut out, "os", std::env::consts::OS);
        line(&mut out, "arch", std::env::consts::ARCH);
        line(&mut out, "time", &rfc3339(at));
        out.push_str(&format!(
            verbatim!("uptime_ms = {}\n"),
            uptime().as_millis()
        ));
        out
    }
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// `path`, a source file the build named, with its `.` and `..` resolved
/// so nothing in it climbs: a relative path that stays in the workspace,
/// as the workspace's own do, is kept; one given whole, or climbing out,
/// reads from its crate's folder, the one before its last `src`
/// (`/…/registry/src/…/gpui-0.3.9/src/app.rs` reads
/// `gpui-0.3.9/src/app.rs`), or with no `src`, its file name.
fn source_path(path: &str) -> String {
    let drive = path.as_bytes().get(1) == Some(&b':');
    let mut escapes = path.starts_with(['/', '\\']) || drive;
    let mut names: Vec<&str> = Vec::new();
    for name in path.split(['/', '\\']) {
        match name {
            "" | "." => {}
            ".." => escapes |= names.pop().is_none(),
            name => names.push(name),
        }
    }
    if !escapes {
        return names.join("/");
    }
    match names.iter().rposition(|name| *name == "src") {
        Some(src) if src > 0 => names[src - 1..].join("/"),
        _ => names.last().copied().unwrap_or_default().to_owned(),
    }
}

/// A panic's location, `file:line:column`, its file as [`source_path`]
/// gives it.
fn location_text(file: &str, line: u32, column: u32) -> String {
    format!(verbatim!("{}:{}:{}"), source_path(file), line, column)
}

/// The entry of [`STD_MESSAGES`] that `message`'s first line is, its
/// numbers left out and its spaces made single: one ending in `:` or `;`
/// matches the start of it, and any other the whole, or the start of it
/// before a `:` (as `not implemented: …` adds the code's own words).
fn std_message(message: &str) -> Option<&'static str> {
    let first = message.lines().next().unwrap_or_default();
    let bare: String = first.chars().filter(|c| !c.is_ascii_digit()).collect();
    let bare = bare.split_whitespace().collect::<Vec<_>>().join(" ");
    STD_MESSAGES.iter().copied().find(|known| {
        if known.ends_with([':', ';']) {
            bare.starts_with(known)
        } else {
            bare.strip_prefix(known)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
        }
    })
}

/// The main thread: the one that installed the hook, if it's `main`.
static MAIN_THREAD: OnceLock<std::thread::ThreadId> = OnceLock::new();

/// What a report says of the thread `current`: `main` for the main
/// thread, nothing for another, whatever its name.
fn thread_field(
    current: std::thread::ThreadId,
    main: Option<std::thread::ThreadId>,
) -> Option<&'static str> {
    (main == Some(current)).then_some("main")
}

/// A backtrace's line, a frame's source at `path:line:column` read as
/// [`source_path`] gives it.
fn backtrace_line(line: &str) -> String {
    let indent = line.len() - line.trim_start().len();
    let Some(at) = line[indent..].strip_prefix("at ") else {
        return line.to_owned();
    };
    let mut parts = at.rsplitn(3, ':');
    let (column, row, path) = (parts.next(), parts.next(), parts.next());
    let numeric = |part: Option<&str>| part.is_some_and(|p| p.parse::<u32>().is_ok());
    match path {
        Some(path) if numeric(column) && numeric(row) => format!(
            verbatim!("{}at {}:{}:{}"),
            &line[..indent],
            source_path(path),
            row.unwrap_or_default(),
            column.unwrap_or_default()
        ),
        _ => format!(verbatim!("{}at {}"), &line[..indent], source_path(at)),
    }
}

/// `text` with `home`, wherever it starts a path or is one, read `~`.
fn tilde(text: &str, home: &str) -> String {
    if home.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(home) {
        let after = &rest[at + home.len()..];
        let whole = after.chars().next().is_none_or(|next| !name_char(next));
        out.push_str(&rest[..at]);
        out.push_str(if whole { "~" } else { home });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Adds `key = "value"` to `out`.
fn line(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push_str(" = ");
    quote(out, value);
    out.push('\n');
}

/// Adds `key = [...]` to `out`, a value a line.
fn list(out: &mut String, key: &str, values: &[String]) {
    out.push_str(key);
    out.push_str(" = [");
    for value in values {
        out.push_str("\n    ");
        quote(out, value);
        out.push(',');
    }
    if !values.is_empty() {
        out.push('\n');
    }
    out.push_str("]\n");
}

/// Adds `value` to `out` as a TOML basic string.
fn quote(out: &mut String, value: &str) {
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The time since this module first ran: the hook's install, or the
/// watchdog's start.
fn uptime() -> Duration {
    started().elapsed()
}

fn started() -> Instant {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    *STARTED.get_or_init(Instant::now)
}

/// `time` in UTC as a file name sorts: `2026-12-04T10-15-02.123Z`.
fn file_stamp(time: SystemTime) -> String {
    rfc3339(time).replace(':', "-")
}

/// `time` as RFC 3339 in UTC, to the millisecond:
/// `2026-12-04T10:15:02.123Z`.
fn rfc3339(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs();
    let (days, of_day) = (secs / 86_400, secs % 86_400);
    let (year, month, day) = civil(days as i64);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60,
        since.subsec_millis()
    )
}

/// The proleptic Gregorian date `days` after 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

// Command ids.

/// The latest command ids, oldest first: process-wide, as the panic hook
/// runs on any thread.
static RECENT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Remembers `id` as the latest command run.
pub fn record_command(id: &str) {
    let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    if recent.len() == RECENT_COMMANDS {
        recent.pop_front();
    }
    recent.push_back(id.to_owned());
}

/// The latest [`RECENT_COMMANDS`] command ids recorded, oldest first. Empty
/// rather than waiting if the list is being written on this thread, as it
/// is when the panic is in [`record_command`].
pub fn recent_commands() -> Vec<String> {
    let recent = match RECENT.try_lock() {
        Ok(recent) => recent,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return Vec::new(),
    };
    recent.iter().cloned().collect()
}

struct RecordingCommands;

impl Global for RecordingCommands {}

/// Records the id of every command
/// [`observe_invocations`](crate::commands::observe_invocations) sees, for
/// the reports: the id alone, as arguments can hold text. Once per app.
pub fn record_commands(cx: &mut App) {
    if cx.has_global::<RecordingCommands>() {
        return;
    }
    cx.set_global(RecordingCommands);
    crate::commands::observe_invocations(cx, |invocation| {
        record_command(invocation.command.as_str());
    });
}

// Panics.

/// Where the panic hook writes: the last [`install_panic_hook`]'s folder.
static PANIC_REPORTS: Mutex<Option<CrashReports>> = Mutex::new(None);

/// A place a panic was reported from this run, its report, and how many
/// panics it has had.
struct Reported {
    /// The folder it was reported to.
    dir: PathBuf,
    location: String,
    path: PathBuf,
    count: u64,
}

/// The places panics were reported from this run. Held while a panic's
/// report is written, so panics on two threads take turns.
static REPORTED: Mutex<Vec<Reported>> = Mutex::new(Vec::new());

/// Has every panic, on any thread, write a report to `reports`, after the
/// panic hook installed before this one runs, which goes on reporting it
/// as before (the default one to stderr). A panic raised where one was
/// reported this run rewrites that report with its own details and the
/// count, so a panic caught and recovered from, as in a parser fed each
/// keystroke, doesn't push every other report out, yet the last one, as a
/// crash after it, is what the report says; once that report is seen or
/// gone, the next is a new one. Called again, it only changes the folder.
pub fn install_panic_hook(reports: CrashReports) {
    static HOOKED: OnceLock<()> = OnceLock::new();
    started();
    let current = std::thread::current();
    if current.name() == Some("main") {
        MAIN_THREAD.get_or_init(|| current.id());
    }
    *PANIC_REPORTS.lock().unwrap_or_else(PoisonError::into_inner) = Some(reports);
    HOOKED.get_or_init(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            previous(info);
            write_panic(info);
        }));
    });
}

fn write_panic(info: &std::panic::PanicHookInfo<'_>) {
    // A panic in the hook aborts before it's run again, so these waits
    // can't be on this thread's own hold.
    let reports = PANIC_REPORTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let Some(reports) = reports else {
        return;
    };
    let at = SystemTime::now();
    let thread = thread_field(std::thread::current().id(), MAIN_THREAD.get().copied());
    // Any payload, `&'static str` or not, can hold anything: only the
    // standard library's own messages are named, from the list.
    let message = info
        .payload_as_str()
        .and_then(std_message)
        .unwrap_or(WITHHELD);
    let location = info
        .location()
        .map(|location| location_text(location.file(), location.line(), location.column()))
        .unwrap_or_default();
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let mut reported = REPORTED.lock().unwrap_or_else(PoisonError::into_inner);
    let earlier = reported
        .iter()
        .position(|place| place.dir == reports.dir && place.location == location);
    let count = earlier.map_or(1, |at| reported[at].count + 1);
    let mut out = reports.head(ReportKind::Panic, at);
    if let Some(thread) = thread {
        line(&mut out, "thread", thread);
    }
    line(&mut out, "message", message);
    line(&mut out, "location", &location);
    out.push_str(&format!(verbatim!("count = {}\n"), count));
    list(&mut out, "commands", &recent_commands());
    let frames: Vec<String> = backtrace.lines().map(backtrace_line).collect();
    list(&mut out, "backtrace", &frames);
    let out = reports.scrub(&out);
    let rewritten = earlier.and_then(|at| {
        reports
            .rewrite(&reported[at].path, &out, false)
            .ok()
            .flatten()
    });
    let path = match rewritten {
        Some(path) => path,
        None => match reports.write(ReportKind::Panic, at, &out) {
            Ok(path) => path,
            // Not remembered: the next panic here tries again.
            Err(error) => {
                eprintln!(verbatim!("couldn't write a crash report: {}"), error);
                return;
            }
        },
    };
    let place = Reported {
        dir: reports.dir.clone(),
        location,
        path,
        count,
    };
    match earlier {
        Some(at) => reported[at] = place,
        None => reported.push(place),
    }
}

// Hangs.

/// A monotonic clock: the time since some start.
pub trait Clock: Send + Sync {
    fn now(&self) -> Duration;
}

/// The system's monotonic clock, which stands still while the machine
/// sleeps, so a sleep is no hang.
pub struct SystemClock(Instant);

impl SystemClock {
    pub fn new() -> Self {
        Self(Instant::now())
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

/// The main thread's heartbeat, which [`HangWatchdog`] watches from
/// another thread: the main thread [beats](Heartbeat::beat) as it runs, and
/// says whether it's to be [watched](Heartbeat::set_watching) at all. A
/// beat, and the watchdog's look at it, each hold its lock, so the last
/// beat, whether it's watched and the stalls ended are always seen
/// together: a beat lands wholly before a look or wholly after it.
pub struct Heartbeat {
    clock: Arc<dyn Clock>,
    state: Mutex<BeatState>,
}

struct BeatState {
    /// The last beat, in milliseconds on the clock.
    last: u64,
    watching: bool,
    /// Stalls a beat ended while watched, for the watchdog to take: seen by
    /// the beat itself, so one that starts and ends between two polls, and
    /// the first beat after one, aren't lost. All are kept until taken: at
    /// most one for each 500 ms the main thread stalled.
    gaps: Vec<Gap>,
}

/// A stall of the heartbeat, from the beat before it to the one after, in
/// milliseconds on its clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Gap {
    since: u64,
    until: u64,
}

/// What a look at the heartbeat sees, all at one moment.
struct Look {
    now: u64,
    last: u64,
    watching: bool,
    gaps: Vec<Gap>,
}

impl Heartbeat {
    /// A heartbeat that beats now, unwatched.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        let now = millis(clock.now());
        Self {
            clock,
            state: Mutex::new(BeatState {
                last: now,
                watching: false,
                gaps: Vec::new(),
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, BeatState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Beats now, keeping the stall it ends, [`HANG_AFTER`] or more since
    /// the last beat while watched, for the watchdog.
    pub fn beat(&self) {
        let mut state = self.state();
        let now = millis(self.clock.now()).max(state.last);
        let since = std::mem::replace(&mut state.last, now);
        if state.watching && now - since >= millis(HANG_AFTER) {
            state.gaps.push(Gap { since, until: now });
        }
    }

    /// Whether a stall is a hang: while a window is open and the app is
    /// active. Beat first when turning it on.
    pub fn set_watching(&self, watching: bool) {
        self.state().watching = watching;
    }

    pub fn watching(&self) -> bool {
        self.state().watching
    }

    /// How long since the last beat.
    pub fn stale(&self) -> Duration {
        let state = self.state();
        Duration::from_millis(millis(self.clock.now()).saturating_sub(state.last))
    }

    /// The time, the last beat, whether it's watched, and the stalls ended
    /// since the last look, taking them.
    fn look(&self) -> Look {
        let mut state = self.state();
        Look {
            now: millis(self.clock.now()).max(state.last),
            last: state.last,
            watching: state.watching,
            gaps: std::mem::take(&mut state.gaps),
        }
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// A hang being reported.
struct OpenHang {
    /// Its report, as it was last written: marked seen, it moves.
    path: PathBuf,
    at: SystemTime,
    /// The last beat before it, on the heartbeat's clock.
    since: u64,
    /// When its report was last written, on the same clock.
    written: u64,
    /// The first beat after it, once there's been one: its end, kept for
    /// a final rewrite that has to be tried again.
    resumed: Option<u64>,
    commands: Vec<String>,
}

/// Writes a hang report once the main thread's [`Heartbeat`] is
/// [`HANG_AFTER`] stale while watched, rewrites it with the duration so
/// far every second, and with the total duration once the heartbeat beats
/// again; and one for each stall that started and ended between two looks.
/// [`HangWatchdog::poll`] looks once; [`HangWatchdog::spawn`] looks every
/// 100 ms on a thread of its own.
pub struct HangWatchdog {
    reports: CrashReports,
    heartbeat: Arc<Heartbeat>,
    open: Option<OpenHang>,
    /// Stalls that ended between polls, oldest first, each kept until its
    /// own report is written.
    ended: VecDeque<Gap>,
}

impl HangWatchdog {
    pub fn new(reports: CrashReports, heartbeat: Arc<Heartbeat>) -> Self {
        Self {
            reports,
            heartbeat,
            open: None,
            ended: VecDeque::new(),
        }
    }

    /// Looks at the heartbeat now.
    pub fn poll(&mut self) {
        let Look {
            now,
            last,
            watching,
            gaps,
        } = self.heartbeat.look();
        let mut gaps = gaps.into_iter();
        if let Some(open) = self.open.as_mut().filter(|open| open.resumed.is_none()) {
            // Its end is the first beat after it, the first stall the beat
            // kept since the look that opened it: taken before the rest.
            let own = gaps
                .as_slice()
                .first()
                .filter(|gap| gap.since == open.since);
            if let Some(gap) = own {
                open.resumed = Some(gap.until);
                gaps.next();
            } else if last > open.since {
                open.resumed = Some(last);
            }
        }
        self.ended.extend(gaps);
        if let Some(mut open) = self.open.take() {
            if let Some(resumed) = open.resumed {
                let duration = Duration::from_millis(resumed - open.since);
                if !self.update(&mut open, duration, true) {
                    // Written next time.
                    self.open = Some(open);
                    return;
                }
                log::warn!(
                    "the main thread ran again after {} ms",
                    duration.as_millis()
                );
                self.write_ended(now);
                return;
            }
            if now.saturating_sub(open.written) >= millis(HANG_UPDATE) {
                let so_far = Duration::from_millis(now.saturating_sub(open.since));
                if self.update(&mut open, so_far, false) {
                    open.written = now;
                }
            }
            self.open = Some(open);
            return;
        }
        self.write_ended(now);
        if !self.ended.is_empty() {
            // Older stalls wait to be written: a hang written before them
            // would be the first the cap removes. It opens once they're
            // written, from the same last beat.
            return;
        }
        let stale = now - last;
        if !watching || stale < millis(HANG_AFTER) {
            return;
        }
        let at = SystemTime::now()
            .checked_sub(Duration::from_millis(stale))
            .unwrap_or(UNIX_EPOCH);
        let commands = recent_commands();
        let text = self.hang_text(at, &commands, Duration::from_millis(stale), false);
        match self
            .reports
            .write(ReportKind::Hang, SystemTime::now(), &text)
        {
            Ok(path) => {
                log::warn!("the main thread hasn't run for {stale} ms");
                self.open = Some(OpenHang {
                    path,
                    at,
                    since: last,
                    written: now,
                    resumed: None,
                    commands,
                });
            }
            Err(error) => log::warn!("couldn't write a hang report: {error}"),
        }
    }

    /// Writes a report of each stall that started and ended between polls,
    /// oldest first, each with its own start and duration, as of `now` on
    /// the heartbeat's clock. At the first that can't be written it stops,
    /// keeping it and the rest for the next poll: a locked or unwritable
    /// folder would fail them all, a second's wait each.
    fn write_ended(&mut self, now: u64) {
        while let Some(&gap) = self.ended.front() {
            let at = SystemTime::now()
                .checked_sub(Duration::from_millis(now.saturating_sub(gap.since)))
                .unwrap_or(UNIX_EPOCH);
            let duration = Duration::from_millis(gap.until - gap.since);
            let text = self.hang_text(at, &recent_commands(), duration, true);
            match self
                .reports
                .write(ReportKind::Hang, SystemTime::now(), &text)
            {
                Ok(_) => {
                    self.ended.pop_front();
                    log::warn!("the main thread didn't run for {} ms", duration.as_millis());
                }
                Err(error) => {
                    log::debug!("couldn't write a hang report: {error}");
                    return;
                }
            }
        }
    }

    /// Rewrites `open`'s report with its duration, where it is now, marked
    /// seen or not; nothing if it has been removed. `false` if it's to be
    /// tried again.
    fn update(&self, open: &mut OpenHang, duration: Duration, resumed: bool) -> bool {
        let text = self.hang_text(open.at, &open.commands, duration, resumed);
        match self.reports.rewrite(&open.path, &text, true) {
            Ok(Some(path)) => {
                open.path = path;
                true
            }
            Ok(None) => true,
            Err(error) => {
                log::debug!("couldn't update a hang report: {error}");
                false
            }
        }
    }

    fn hang_text(
        &self,
        at: SystemTime,
        commands: &[String],
        duration: Duration,
        resumed: bool,
    ) -> String {
        let mut out = self.reports.head(ReportKind::Hang, at);
        line(&mut out, "thread", "main");
        out.push_str(&format!(
            verbatim!("stalled_after_ms = {}\n"),
            HANG_AFTER.as_millis()
        ));
        out.push_str(&format!(
            verbatim!("duration_ms = {}\n"),
            duration.as_millis()
        ));
        out.push_str(&format!(verbatim!("resumed = {}\n"), resumed));
        list(&mut out, "commands", commands);
        out
    }

    /// Polls every 100 ms on a thread of its own, until every other holder
    /// of the heartbeat has dropped it.
    pub fn spawn(mut self) -> io::Result<JoinHandle<()>> {
        std::thread::Builder::new()
            .name(verbatim!("hang watchdog").into())
            .spawn(move || {
                while Arc::strong_count(&self.heartbeat) > 1 {
                    std::thread::sleep(WATCHDOG_POLL);
                    self.poll();
                }
            })
    }
}

/// The app's main-thread heartbeat, once [`start_heartbeat`] has started
/// it.
struct Watching(Arc<Heartbeat>);

impl Global for Watching {}

/// Watches the app's main thread for hangs, reported to `reports`, and
/// records the commands it runs for those and the panic hook's: a
/// [`HangWatchdog`] on a thread of its own watches the heartbeat
/// [`start_heartbeat`] beats. A host also calls
/// [`watch_window_activation`] for each window and [`beat`] after each
/// frame. Once per app.
pub fn watch_main_thread(reports: CrashReports, cx: &mut App) {
    record_commands(cx);
    if cx.has_global::<Watching>() {
        return;
    }
    started();
    let heartbeat = Arc::new(Heartbeat::new(Arc::new(SystemClock::new())));
    if let Err(error) = HangWatchdog::new(reports, heartbeat.clone()).spawn() {
        log::warn!("couldn't start the hang watchdog: {error}");
        return;
    }
    start_heartbeat(heartbeat, cx);
}

/// Has the main thread beat `heartbeat` as it runs, and watch it while one
/// of the app's windows is active: as a window is activated or
/// deactivated ([`watch_window_activation`]) or closed, on each keystroke,
/// after each frame ([`beat`]), and from a task of its own every 100 ms
/// while a window is active, every second while none is. Once per app;
/// [`watch_main_thread`] calls it with the system's clock.
pub fn start_heartbeat(heartbeat: Arc<Heartbeat>, cx: &mut App) {
    if cx.has_global::<Watching>() {
        return;
    }
    cx.set_global(Watching(heartbeat.clone()));
    cx.observe_keystrokes(|_, _, cx| beat(cx)).detach();
    cx.on_window_closed(|cx, _| {
        let active = cx.active_window().is_some();
        if let Some(Watching(heartbeat)) = cx.try_global::<Watching>() {
            heartbeat.beat();
            heartbeat.set_watching(active);
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        loop {
            let active = cx.update(|cx| cx.active_window().is_some());
            heartbeat.beat();
            heartbeat.set_watching(active);
            let wait = if active { BEAT } else { IDLE_BEAT };
            cx.background_executor().timer(wait).await;
        }
    })
    .detach();
}

/// Beats the app's main-thread heartbeat, if [`start_heartbeat`] started
/// one: for a host to call after each frame, which is the main thread
/// running.
pub fn beat(cx: &App) {
    if let Some(Watching(heartbeat)) = cx.try_global::<Watching>() {
        heartbeat.beat();
    }
}

/// Watches `window`'s activation for the heartbeat: as it's activated, the
/// main thread is watched at once, and as it's deactivated, no longer,
/// unless another window of the app is active. For as long as `cx`'s
/// entity, the window's root view, lives.
pub fn watch_window_activation<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
    cx.observe_window_activation(window, |_, window, cx| {
        let this = window.window_handle().window_id();
        let active = window.is_window_active()
            || cx
                .active_window()
                .is_some_and(|other| other.window_id() != this);
        if let Some(Watching(heartbeat)) = cx.try_global::<Watching>() {
            heartbeat.beat();
            heartbeat.set_watching(active);
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder for one test.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            verbatim!("kiln-crash-unit-{}-{}"),
            std::process::id(),
            name
        ));
        fs::remove_dir_all(&dir).ok();
        dir
    }

    #[test]
    fn home_reads_tilde_only_as_a_whole_folder() {
        let text = "/home/ann/x.rs and /home/ann and /home/anne/y and /home/ann.d";
        assert_eq!(
            tilde(text, "/home/ann"),
            "~/x.rs and ~ and /home/anne/y and /home/ann.d"
        );
    }

    #[test]
    fn strings_are_toml_basic_strings() {
        let mut out = String::new();
        quote(&mut out, "a \"b\" \\ c\n\t\u{1}");
        assert_eq!(out, r#""a \"b\" \\ c\n\t\u0001""#);
    }

    #[test]
    fn stamps_are_utc_and_sort() {
        let at = UNIX_EPOCH + Duration::from_millis(1_796_379_302_123);
        assert_eq!(rfc3339(at), "2026-12-04T10:15:02.123Z");
        assert_eq!(file_stamp(at), "2026-12-04T10-15-02.123Z");
    }

    /// A standard library message is named from the list, its numbers
    /// left out; any other message, however it was raised, is withheld.
    #[test]
    fn messages_are_named_from_the_list() {
        assert_eq!(
            std_message("index out of bounds: the len is 3 but the index is 17"),
            Some("index out of bounds: the len is but the index is")
        );
        assert_eq!(
            std_message("called `Result::unwrap()` on an `Err` value: \"secret\""),
            Some("called `Result::unwrap()` on an `Err` value:")
        );
        assert_eq!(
            std_message("assertion `left == right` failed\n  left: \"a\"\n right: \"b\""),
            Some("assertion `left == right` failed")
        );
        for other in [
            "parse failed: the user's secret line",
            "a literal secret",
            "not implemented yet, says the secret",
            "/home/ann/.config/app/../../Documents/x.txt",
            "/home/ann/.config/app/x:/etc/passwd",
        ] {
            assert_eq!(std_message(other), None, "{other}");
        }
    }

    /// The thread is `main` for the main thread and left out for any other,
    /// whatever its name.
    #[test]
    fn only_the_main_thread_is_named() {
        let here = std::thread::current().id();
        let other = std::thread::spawn(|| std::thread::current().id())
            .join()
            .unwrap();
        assert_eq!(thread_field(here, Some(here)), Some("main"));
        assert_eq!(thread_field(other, Some(here)), None);
        assert_eq!(thread_field(here, None), None);
    }

    /// The home folder, wherever it's left in a report, reads `~`.
    #[test]
    fn the_home_folder_reads_tilde_in_a_report() {
        let reports = CrashReports::new("/x", "1").with_home(Some("/home/ann/".into()));
        assert_eq!(
            reports.scrub("at /home/ann/src/a.rs and /home/anne"),
            "at ~/src/a.rs and /home/anne"
        );
    }

    /// Source paths read from their crate's folder, or as the workspace
    /// gives them.
    #[test]
    fn source_paths_read_from_their_crate() {
        assert_eq!(
            source_path("/home/ann/.cargo/registry/src/index.crates.io-1/gpui-0.3.9/src/app.rs"),
            "gpui-0.3.9/src/app.rs"
        );
        assert_eq!(
            source_path("/rustc/abc123/library/std/src/panicking.rs"),
            "std/src/panicking.rs"
        );
        assert_eq!(source_path("C:\\Users\\ann\\build\\gen.rs"), "gen.rs");
        assert_eq!(
            source_path("kiln/crates/kiln-platform/tests/crash_report.rs"),
            "kiln/crates/kiln-platform/tests/crash_report.rs"
        );
        assert_eq!(
            source_path("../../ann/secret/src/lib.rs"),
            "secret/src/lib.rs"
        );
        // Nothing kept climbs, however the `..` are placed.
        assert_eq!(
            source_path("../../outside/src/../../Documents/secret.rs"),
            "secret.rs"
        );
        assert_eq!(
            source_path("/home/ann/x/src/../../../Documents/src/a.rs"),
            "Documents/src/a.rs"
        );
        assert_eq!(source_path("crates/a/../b/src/./c.rs"), "crates/b/src/c.rs");
        assert_eq!(
            location_text("../../outside/src/../../Documents/secret.rs", 3, 9),
            "secret.rs:3:9"
        );
        assert_eq!(
            backtrace_line("      at ../../outside/src/../../Documents/secret.rs:3:9"),
            "      at secret.rs:3:9"
        );
        assert_eq!(
            backtrace_line(
                "             at /home/ann/.cargo/git/checkouts/x-1/ab12/crates/y/src/lib.rs:12:5"
            ),
            "             at y/src/lib.rs:12:5"
        );
        assert_eq!(backtrace_line("   3: kiln::run"), "   3: kiln::run");
    }

    /// Reports written in one millisecond list in the order written, past
    /// ten of them too, and pruning keeps the newest.
    #[test]
    fn reports_of_one_millisecond_keep_their_order() {
        let dir = folder("order");
        let reports = CrashReports::new(&dir, "1");
        let at = UNIX_EPOCH + Duration::from_millis(1_796_379_302_123);
        for n in 0..KEPT_REPORTS + 5 {
            reports
                .write(ReportKind::Panic, at, &format!("n = {n}\n"))
                .unwrap();
        }
        let texts: Vec<String> = reports.list().iter().map(|r| r.text().unwrap()).collect();
        let expected: Vec<String> = (5..KEPT_REPORTS + 5)
            .map(|n| format!("n = {n}\n"))
            .collect();
        assert_eq!(texts, expected);
        fs::remove_dir_all(&dir).ok();
    }

    /// A report marked seen keeps its name: the next written that
    /// millisecond takes another, after it.
    #[test]
    fn a_seen_report_keeps_its_name() {
        let dir = folder("seen");
        let reports = CrashReports::new(&dir, "1");
        let at = UNIX_EPOCH + Duration::from_millis(1_796_379_302_123);
        let first = reports.write(ReportKind::Hang, at, "first\n").unwrap();
        let seen = reports.mark_seen(&reports.list()[0]).unwrap();
        let second = reports.write(ReportKind::Hang, at, "second\n").unwrap();
        assert_ne!(first, second);
        assert_eq!(seen.text().unwrap(), "first\n");
        let listed: Vec<String> = reports.list().iter().map(|r| r.text().unwrap()).collect();
        assert_eq!(listed, ["first\n", "second\n"]);
        fs::remove_dir_all(&dir).ok();
    }

    /// Threads writing at once, in one millisecond, each get a report of
    /// their own, whole, and leave no file behind.
    #[test]
    fn writers_at_once_each_get_a_report() {
        let dir = folder("writers");
        let reports = CrashReports::new(&dir, "1");
        let at = UNIX_EPOCH + Duration::from_millis(1_796_379_302_123);
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let reports = reports.clone();
                std::thread::spawn(move || {
                    for n in 0..2 {
                        let text = format!("writer = {t}\nn = {n}\n{}\n", "x".repeat(4096));
                        reports.write(ReportKind::Panic, at, &text).unwrap();
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let mut texts: Vec<String> = reports.list().iter().map(|r| r.text().unwrap()).collect();
        assert_eq!(texts.len(), 16);
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), 16, "no report overwrote another");
        let others: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_str().is_some_and(|name| name.ends_with(".tmp")))
            .collect();
        assert!(others.is_empty(), "{others:?}");
        fs::remove_dir_all(&dir).ok();
    }

    thread_local! {
        /// How many of this thread's next writes fail.
        pub(super) static FAILING_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A clock a test moves by hand.
    #[derive(Default)]
    struct HandClock(AtomicU64);

    impl Clock for HandClock {
        fn now(&self) -> Duration {
            Duration::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    /// A hang's final rewrite that has to wait for the folder's lock
    /// records the duration to the first beat after it, not to a later one.
    #[test]
    fn a_final_update_tried_again_keeps_the_first_resume() {
        let dir = folder("retry");
        let reports = CrashReports::new(&dir, "1");
        let clock = Arc::new(HandClock::default());
        let heartbeat = Arc::new(Heartbeat::new(clock.clone()));
        heartbeat.set_watching(true);
        let mut watchdog = HangWatchdog::new(reports.clone(), heartbeat.clone());
        clock.0.store(600, Ordering::SeqCst);
        watchdog.poll();
        clock.0.store(900, Ordering::SeqCst);
        heartbeat.beat();
        let held = reports.lock(WRITE_WAIT).expect("the lock");
        watchdog.poll();
        assert!(
            reports.list()[0]
                .text()
                .unwrap()
                .contains("resumed = false\n")
        );
        clock.0.store(5000, Ordering::SeqCst);
        heartbeat.beat();
        drop(held);
        watchdog.poll();
        let report = reports.list()[0].text().unwrap();
        assert!(report.contains("duration_ms = 900\n"), "{report}");
        assert!(report.contains("resumed = true\n"), "{report}");
        fs::remove_dir_all(&dir).ok();
    }

    /// A backlog write that fails leaves a newer hang unwritten until the
    /// backlog is written, so the reports keep the stalls' order and the
    /// cap removes the oldest stalls, never the newer hang.
    #[test]
    fn a_newer_hang_waits_behind_a_failed_backlog() {
        let dir = folder("backlog");
        let reports = CrashReports::new(&dir, "1");
        let clock = Arc::new(HandClock::default());
        let heartbeat = Arc::new(Heartbeat::new(clock.clone()));
        heartbeat.set_watching(true);
        let mut watchdog = HangWatchdog::new(reports.clone(), heartbeat.clone());
        let mut now = 0;
        for stall in 7001..=7022 {
            now += stall;
            clock.0.store(now, Ordering::SeqCst);
            heartbeat.beat();
        }
        // A newer hang, 600 ms stale, as the first backlog write fails.
        clock.0.store(now + 600, Ordering::SeqCst);
        FAILING_WRITES.with(|left| left.set(1));
        watchdog.poll();
        assert!(reports.list().is_empty(), "{:?}", reports.list());
        watchdog.poll();
        clock.0.store(now + 2000, Ordering::SeqCst);
        heartbeat.beat();
        watchdog.poll();
        let texts: Vec<String> = reports.list().iter().map(|r| r.text().unwrap()).collect();
        let durations: Vec<&str> = texts
            .iter()
            .map(|text| {
                text.lines()
                    .find_map(|line| line.strip_prefix("duration_ms = "))
                    .unwrap()
            })
            .collect();
        let mut newest: Vec<String> = (7004..=7022).map(|n: u32| n.to_string()).collect();
        newest.push("2000".to_owned());
        assert_eq!(durations, newest);
        assert!(texts.iter().all(|text| text.contains("resumed = true\n")));
        fs::remove_dir_all(&dir).ok();
    }

    /// A write that can't have the folder's lock in time writes nothing,
    /// and marking seen waits for it too, so no name, seen mark or pruning
    /// races another.
    #[test]
    fn a_write_without_the_lock_writes_nothing() {
        let dir = folder("unlocked");
        let reports = CrashReports::new(&dir, "1");
        let at = UNIX_EPOCH + Duration::from_millis(1_796_379_302_123);
        reports.write(ReportKind::Hang, at, "first\n").unwrap();
        let held = reports.lock(WRITE_WAIT).expect("the lock");
        let other = reports.clone();
        let error = std::thread::spawn(move || other.write(ReportKind::Panic, at, "second\n"))
            .join()
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        let marking = reports.clone();
        let first = reports.list().remove(0);
        let error = std::thread::spawn(move || marking.mark_seen(&first))
            .join()
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        drop(held);
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != ".lock")
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(!reports.list()[0].seen);
        fs::remove_dir_all(&dir).ok();
    }
}
