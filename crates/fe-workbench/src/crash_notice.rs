// SPDX-License-Identifier: Apache-2.0

//! "Tenmoku quit unexpectedly": on the launch after a crash or a hang, a
//! toast offers to report it (T2122 §4, part 2).
//!
//! [`offer_crash_report`] reads the [`CrashReports`] folder kiln-platform's
//! panic hook and hang watchdog write, off the main thread. If a report
//! there is unseen and no more than [`OFFERED_FOR`] old, the newest is
//! offered in a toast in the launch's first window: "Tenmoku quit
//! unexpectedly" for a panic, "Tenmoku stopped responding" for a hang, with
//! Report on GitHub… and Dismiss. It's a question ([`Toast::choices`]), so
//! focus stays where it is and the toast stays until it's answered. A hang
//! the app came back from within [`HANG_OFFERED_AFTER`] is a pause, not one
//! to report: it's kept in the folder but never offered.
//!
//! Whatever the answer, or none (closed, Escape, Dismiss Notifications),
//! that report and the older unseen ones it stands for are marked seen, so
//! none is offered again. Report on GitHub… then opens the repository's
//! new-issue page in the browser, its title and body filled in from the
//! report, and only with what the app's own data proves of it: the
//! version, as numbers; the OS and arch, among the standard library's names
//! for them; the message, one of the standard library's (as the hook writes
//! it), or how long a hang lasted; and the last command ids, each one the
//! app registers, cut so the URL fits [`MAX_URL`]. The report's location
//! and stack, which nothing here can prove are the app's, stay out: the
//! body says where the full report is and, on macOS, names the newest
//! Tenmoku `.ips` in `~/Library/Logs/DiagnosticReports` written since, for
//! the user to attach. Nothing is sent: the user's browser opens a page the
//! user can edit, submit or close. The home folder in the URL reads `~`.
//! The newest report is the newest by the time it holds, as a panic raised
//! again rewrites its earlier report with the later time.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use fe_command::{CommandId, Value};
use fe_keymap::{CatalogError, CommandCatalog as _};
use futures::channel::oneshot;
use gpui::{App, AppContext as _, WindowHandle};
use kiln_l10n::{tr, verbatim};
use kiln_platform::crash_report::{CrashReports, Report, ReportKind, STD_MESSAGES, WITHHELD};

use crate::{Workbench, workbench::toast::Toast};

/// How long after it was written a report is offered.
pub const OFFERED_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// How long a hang the app came back from lasted to be offered.
const HANG_OFFERED_AFTER: Duration = Duration::from_secs(5);

/// The longest URL the new-issue page is opened with, in bytes: what
/// GitHub and browsers take.
pub const MAX_URL: usize = 8 * 1024;

/// The repository's new-issue page.
const NEW_ISSUE: &str = "https://github.com/tenmoku-editor/tenmoku/issues/new";

/// How many of the last command ids the body names, at most: fewer if the
/// URL wouldn't fit.
const LAST_COMMANDS: usize = 20;

/// Where the reports are, and what else the notice reads: see
/// [`offer_crash_report`].
#[derive(Clone, Debug)]
pub struct CrashNotice {
    reports: CrashReports,
    home: Option<PathBuf>,
    diagnostic_reports: Option<PathBuf>,
    /// The reports in the folder when it was made: only these are offered,
    /// so none this run writes is, however soon after.
    existing: Arc<HashSet<PathBuf>>,
    /// What shows a report in the OS's file manager, when the issue can't
    /// spell out where it is.
    reveal: fn(&Path, &mut App),
}

impl CrashNotice {
    /// The reports in `reports` now, from runs before this one if it's made
    /// at launch (it reads the folder's names), with the user's home folder
    /// read `~` and, on macOS, the system's crash reports in
    /// `~/Library/Logs/DiagnosticReports`.
    pub fn new(reports: CrashReports) -> Self {
        let home = std::env::home_dir().filter(|home| home.parent().is_some());
        let diagnostic_reports = cfg!(target_os = "macos")
            .then(|| home.as_ref())
            .flatten()
            .map(|home| home.join(verbatim!("Library/Logs/DiagnosticReports")));
        let existing = (reports.list().into_iter())
            .map(|report| report.path)
            .collect();
        Self {
            reports,
            home,
            diagnostic_reports,
            existing: Arc::new(existing),
            reveal: reveal_in_file_manager,
        }
    }

    /// The same, showing a report in the file manager with `reveal`: for
    /// tests, as GPUI's test platform can't.
    pub fn with_reveal(mut self, reveal: fn(&Path, &mut App)) -> Self {
        self.reveal = reveal;
        self
    }

    /// The same, with `home` read `~` in place of the user's home folder.
    pub fn with_home(mut self, home: Option<PathBuf>) -> Self {
        self.home = home;
        self
    }

    /// The same, looking for the system's `.ips` crash reports in `dir`,
    /// or nowhere.
    pub fn with_diagnostic_reports(mut self, dir: Option<PathBuf>) -> Self {
        self.diagnostic_reports = dir;
        self
    }

    /// The report to offer, if there's one: the newest unseen one written
    /// in the folder when the notice was made and in the [`OFFERED_FOR`]
    /// before `now`,
    /// read, with the older unseen ones it stands for.
    fn find(&self, now: SystemTime) -> Option<Offer> {
        let mut recent: Vec<(Report, Fields)> = (self.reports.unseen().into_iter())
            .filter_map(|report| {
                let text = report.text().ok()?;
                let fields = Fields::read(&report, &text);
                let age = now.duration_since(fields.time).unwrap_or_default();
                (age <= OFFERED_FOR && !fields.brief() && self.existing.contains(&report.path))
                    .then_some((report, fields))
            })
            .collect();
        // By when each says it was written: a panic raised again rewrites
        // its earlier report, name and all, with the later time.
        recent.sort_by_key(|(_, fields)| fields.time);
        let (report, fields) = recent.pop()?;
        Some(Offer {
            report,
            fields,
            older: recent.into_iter().map(|(report, _)| report).collect(),
        })
    }

    /// The newest of the app's `.ips` files written at or after `since`.
    fn ips_since(&self, since: SystemTime) -> Option<PathBuf> {
        let entries = fs::read_dir(self.diagnostic_reports.as_ref()?).ok()?;
        let prefix = format!(verbatim!("{}-"), fe_config::APP_NAME);
        entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name();
                let name = name.to_str()?;
                if !name.starts_with(&prefix) || !name.ends_with(verbatim!(".ips")) {
                    return None;
                }
                let modified = entry.metadata().ok()?.modified().ok()?;
                (modified >= since).then(|| (modified, entry.path()))
            })
            .max()
            .map(|(_, path)| path)
    }

    /// `text` with the home folder read `~`.
    fn scrub(&self, text: &str) -> String {
        match self.home.as_deref().and_then(Path::to_str) {
            Some(home) => tilde(text, home.trim_end_matches(['/', '\\'])),
            None => text.to_owned(),
        }
    }
}

/// A report to offer.
struct Offer {
    report: Report,
    fields: Fields,
    /// The older unseen reports, marked seen with it.
    older: Vec<Report>,
}

/// What the issue may say of a report: the fields of it the app's own data
/// proves, so none can hold other text.
struct Fields {
    kind: ReportKind,
    /// When it was written: its `time`, or else the file's.
    time: SystemTime,
    version: String,
    os: String,
    arch: String,
    /// One of the standard library's messages, or the hook's withheld line.
    message: Option<&'static str>,
    count: Option<i64>,
    duration_ms: Option<i64>,
    /// Whether the app came back from the hang.
    resumed: bool,
    /// Oldest first.
    commands: Vec<String>,
}

impl Fields {
    /// Whether it's a hang the app came back from within
    /// [`HANG_OFFERED_AFTER`].
    fn brief(&self) -> bool {
        self.kind == ReportKind::Hang
            && self.resumed
            && (self.duration_ms)
                .and_then(|ms| u64::try_from(ms).ok())
                .is_some_and(|ms| Duration::from_millis(ms) < HANG_OFFERED_AFTER)
    }

    fn read(report: &Report, text: &str) -> Self {
        let table: toml::Table = toml::from_str(text).unwrap_or_default();
        let string = |key: &str| table.get(key).and_then(toml::Value::as_str);
        let integer = |key: &str| table.get(key).and_then(toml::Value::as_integer);
        let strings = |key: &str| -> Vec<String> {
            (table.get(key).and_then(toml::Value::as_array))
                .map(|values| {
                    (values.iter())
                        .filter_map(toml::Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        };
        let modified = || {
            fs::metadata(&report.path)
                .and_then(|meta| meta.modified())
                .ok()
        };
        let time = (string(verbatim!("time")))
            .and_then(parse_time)
            .or_else(modified)
            .unwrap_or(UNIX_EPOCH);
        let message = string(verbatim!("message")).map(|message| {
            (STD_MESSAGES.iter().copied())
                .find(|known| *known == message)
                .unwrap_or(WITHHELD)
        });
        // Only the app's own commands: an id it registers, parsed as
        // `CommandId` parses them.
        let catalog = crate::command_catalog();
        let commands: Vec<String> = (strings(verbatim!("commands")).into_iter())
            .filter(|id| {
                CommandId::parse(id).is_ok_and(|id| {
                    catalog.check(&id, &Value::Null) != Err(CatalogError::UnknownCommand)
                })
            })
            .collect();
        let skip = commands.len().saturating_sub(LAST_COMMANDS);
        Self {
            kind: report.kind,
            time,
            version: checked(string(verbatim!("version")), version),
            os: checked(string(verbatim!("os")), |os| OSES.contains(&os)),
            arch: checked(string(verbatim!("arch")), |arch| ARCHES.contains(&arch)),
            message: (report.kind == ReportKind::Panic).then(|| message.unwrap_or(WITHHELD)),
            count: integer(verbatim!("count")),
            duration_ms: integer(verbatim!("duration_ms")),
            resumed: (table.get(verbatim!("resumed")))
                .and_then(toml::Value::as_bool)
                .unwrap_or_default(),
            commands: commands.into_iter().skip(skip).collect(),
        }
    }
}

// Every field the issue takes from a report is checked against what the
// app's own data proves. A report is the app's own, but it's a file anyone
// can edit. The message is one of `STD_MESSAGES`, the OS and arch are among
// the standard library's names for them, the version is numbers, and each
// command id is one the app registers: none can hold other text. Anything
// else in a report is left out; a field of these that isn't what the app
// writes reads as `UNREADABLE`.

/// What a field that isn't what the app writes reads as.
const UNREADABLE: &str = verbatim!("(unreadable)");

/// `value` if it's there and `shaped`, else [`UNREADABLE`].
fn checked(value: Option<&str>, shaped: impl Fn(&str) -> bool) -> String {
    value
        .filter(|value| shaped(value))
        .unwrap_or(UNREADABLE)
        .to_owned()
}

/// A version as the app's are numbered, numbers alone: `1.2.3`, or a
/// pre-release, `0.4.0-preview.4`.
fn version(text: &str) -> bool {
    let numbers = |text: &str, count: usize| {
        let parts: Vec<&str> = text.split('.').collect();
        parts.len() == count
            && (parts.iter()).all(|part| {
                !part.is_empty() && part.len() <= 9 && part.chars().all(|c| c.is_ascii_digit())
            })
    };
    match text.split_once('-') {
        None => numbers(text, 3),
        Some((release, pre)) => {
            numbers(release, 3)
                && PRE_RELEASES.iter().any(|name| {
                    (pre.strip_prefix(name))
                        .and_then(|rest| rest.strip_prefix('.'))
                        .is_some_and(|rest| numbers(rest, 1))
                })
        }
    }
}

/// The names a pre-release version is given, before its number.
const PRE_RELEASES: &[&str] = &[
    verbatim!("preview"),
    verbatim!("alpha"),
    verbatim!("beta"),
    verbatim!("rc"),
];

/// `std::env::consts::OS`'s values.
const OSES: &[&str] = &[
    verbatim!("linux"),
    verbatim!("macos"),
    verbatim!("windows"),
    verbatim!("freebsd"),
    verbatim!("openbsd"),
    verbatim!("netbsd"),
    verbatim!("dragonfly"),
    verbatim!("illumos"),
    verbatim!("solaris"),
    verbatim!("android"),
    verbatim!("ios"),
    verbatim!("haiku"),
];

/// `std::env::consts::ARCH`'s values.
const ARCHES: &[&str] = &[
    verbatim!("x86_64"),
    verbatim!("aarch64"),
    verbatim!("x86"),
    verbatim!("arm"),
    verbatim!("riscv64"),
    verbatim!("loongarch64"),
    verbatim!("powerpc64"),
    verbatim!("powerpc"),
    verbatim!("s390x"),
    verbatim!("mips"),
    verbatim!("mips64"),
    verbatim!("sparc64"),
];

/// Offers the newest unseen crash or hang report in `notice`'s folder, if
/// one was written in the last [`OFFERED_FOR`], in a toast in `window`: see
/// the module's docs. Once, for the launch's first window.
pub fn offer_crash_report(window: WindowHandle<Workbench>, notice: CrashNotice, cx: &mut App) {
    let now = SystemTime::now();
    cx.spawn(async move |cx| {
        let found = cx.background_spawn({
            let notice = notice.clone();
            async move { notice.find(now) }
        });
        let Some(offer) = found.await else {
            return;
        };
        let (answer, answered) = oneshot::channel::<Option<usize>>();
        let message = match offer.fields.kind {
            ReportKind::Panic => tr!("workbench-crash-quit", app = fe_config::APP_NAME),
            ReportKind::Hang => tr!("workbench-crash-hang", app = fe_config::APP_NAME),
        };
        let titles = vec![
            tr!("workbench-crash-report").to_string(),
            tr!("workbench-crash-dismiss").to_string(),
        ];
        let toast = Toast::warning(message)
            .detail(tr!("workbench-crash-detail"))
            .choices(titles, move |choice| {
                answer.send(choice).ok();
            });
        let shown = window.update(cx, |workbench, _, cx| {
            workbench
                .toasts
                .update(cx, |layer, cx| layer.push(toast, cx));
        });
        if shown.is_err() {
            return;
        }
        let choice = answered.await.ok().flatten();
        let Offer {
            report,
            fields,
            older,
        } = offer;
        // Seen whatever the answer: it's been offered.
        let seen = cx
            .background_spawn({
                let notice = notice.clone();
                async move {
                    for report in &older {
                        if let Err(error) = notice.reports.mark_seen(report) {
                            log::warn!("couldn't mark a crash report seen: {error}");
                        }
                    }
                    match notice.reports.mark_seen(&report) {
                        Ok(seen) => seen,
                        Err(error) => {
                            log::warn!("couldn't mark a crash report seen: {error}");
                            report
                        }
                    }
                }
            })
            .await;
        if choice != Some(0) {
            return;
        }
        let ips = cx
            .background_spawn({
                let notice = notice.clone();
                let since = fields.time;
                async move { notice.ips_since(since) }
            })
            .await;
        let (url, compact) = issue_url(&notice, &fields, &seen.path, ips.as_deref());
        cx.update(|cx| {
            // Named by its file name alone, the report is shown where it is,
            // as the issue's text says.
            if compact {
                (notice.reveal)(&seen.path, cx);
            }
            cx.open_url(&url);
        });
    })
    .detach();
}

/// The new-issue page's URL for the report at `path`, `fields`, naming the
/// system's report `ips` if there's one: at most [`MAX_URL`] long. To fit,
/// its oldest commands go first; if it still doesn't, the two files are
/// named by their names and the folders they're in described, not spelled
/// out (the report is then shown in the file manager), and the oldest
/// commands go again. Named so, the body is bounded (a file's name is at
/// most 255 bytes) well within [`MAX_URL`], so both files are always named
/// whole. With whether they're named so.
fn issue_url(
    notice: &CrashNotice,
    fields: &Fields,
    path: &Path,
    ips: Option<&Path>,
) -> (String, bool) {
    let title = notice.scrub(&title(fields));
    let head = format!(verbatim!("{}?title={}&body="), NEW_ISSUE, encode(&title));
    let mut url = String::new();
    for compact in [false, true] {
        for commands in (0..=fields.commands.len()).rev() {
            let body = notice.scrub(&body(fields, path, ips, commands, compact));
            url = head.clone() + &encode(&body);
            if url.len() <= MAX_URL {
                return (url, compact);
            }
        }
    }
    (url, true)
}

/// Shows `path` in the OS's file manager: through the workbench's
/// [`RevealSeam`](crate::path_commands::RevealSeam) if a test set one, as
/// Reveal in Finder does, else GPUI's.
fn reveal_in_file_manager(path: &Path, cx: &mut App) {
    match cx.try_global::<crate::path_commands::RevealSeam>().copied() {
        Some(crate::path_commands::RevealSeam(reveal)) => reveal(path, cx),
        None => cx.reveal_path(path),
    }
}

/// The issue's title.
fn title(fields: &Fields) -> String {
    match fields.kind {
        ReportKind::Panic => tr!(
            "workbench-crash-issue-title-panic",
            message = fields.message.unwrap_or(WITHHELD)
        )
        .to_string(),
        ReportKind::Hang => tr!(
            "workbench-crash-issue-title-hang",
            seconds = seconds(fields.duration_ms)
        )
        .to_string(),
    }
}

/// The issue's body, Markdown, with the last `commands` command ids, and
/// the files to attach by their paths, or `compact`, by their names and
/// the folders they're in.
fn body(
    fields: &Fields,
    path: &Path,
    ips: Option<&Path>,
    commands: usize,
    compact: bool,
) -> String {
    let mut out = String::new();
    let mut para = |text: String| {
        out.push_str(&text);
        out.push_str("\n\n");
    };
    para(tr!("workbench-crash-issue-prompt").to_string());
    para(format!(
        verbatim!("### {}"),
        tr!("workbench-crash-issue-report")
    ));
    let mut facts = vec![
        tr!(
            "workbench-crash-issue-version",
            version = fields.version.as_str()
        )
        .to_string(),
        tr!(
            "workbench-crash-issue-os",
            os = fields.os.as_str(),
            arch = fields.arch.as_str()
        )
        .to_string(),
    ];
    match fields.kind {
        ReportKind::Panic => {
            facts.push(
                tr!(
                    "workbench-crash-issue-message",
                    message = fields.message.unwrap_or(WITHHELD)
                )
                .to_string(),
            );
            if let Some(count) = fields.count.filter(|count| *count > 1) {
                facts.push(tr!("workbench-crash-issue-count", count = count).to_string());
            }
        }
        ReportKind::Hang => {
            facts.push(
                tr!(
                    "workbench-crash-issue-duration",
                    seconds = seconds(fields.duration_ms)
                )
                .to_string(),
            );
        }
    }
    let facts: Vec<String> = facts
        .into_iter()
        .map(|fact| format!(verbatim!("- {}"), fact))
        .collect();
    para(facts.join("\n"));
    let name = |path: &Path| {
        let name = path.file_name().unwrap_or(path.as_os_str());
        code(&name.to_string_lossy())
    };
    para(match compact {
        false => tr!(
            "workbench-crash-issue-full-report",
            path = code(&path.display().to_string())
        )
        .to_string(),
        true => tr!(
            "workbench-crash-issue-full-report-named",
            file = name(path),
            app = fe_config::APP_NAME
        )
        .to_string(),
    });
    if let Some(ips) = ips {
        para(match compact {
            false => tr!(
                "workbench-crash-issue-ips",
                path = code(&ips.display().to_string())
            )
            .to_string(),
            true => tr!("workbench-crash-issue-ips-named", file = name(ips)).to_string(),
        });
    }
    if commands > 0 {
        para(format!(
            verbatim!("### {}"),
            tr!("workbench-crash-issue-commands")
        ));
        let skip = fields.commands.len() - commands;
        let ids: Vec<String> = (fields.commands.iter().skip(skip))
            .map(|id| code(id))
            .collect();
        para(ids.join(", "));
    }
    out.truncate(out.trim_end().len());
    out.push('\n');
    out
}

/// `text` as inline code.
fn code(text: &str) -> String {
    let fence = "`".repeat(longest_run(text, '`') + 1);
    format!(verbatim!("{}{}{}"), fence, text, fence)
}

fn longest_run(text: &str, c: char) -> usize {
    let (mut longest, mut run) = (0, 0);
    for next in text.chars() {
        run = if next == c { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

/// A duration in milliseconds as whole seconds, at least 1.
fn seconds(ms: Option<i64>) -> i64 {
    (ms.unwrap_or_default() / 1000).max(1)
}

/// `text` percent-encoded for a URL's query: everything but the
/// unreserved characters.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            byte => out.push_str(&format!(verbatim!("%{:02X}"), byte)),
        }
    }
    out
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
        let whole = (after.chars().next())
            .is_none_or(|next| !(next.is_alphanumeric() || matches!(next, '_' | '-' | '.')));
        out.push_str(&rest[..at]);
        out.push_str(if whole { "~" } else { home });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// An RFC 3339 time in UTC, as a report writes it:
/// `2026-12-04T10:15:02.123Z`.
fn parse_time(text: &str) -> Option<SystemTime> {
    let datetime: toml::value::Datetime = text.parse().ok()?;
    let (date, time) = (datetime.date?, datetime.time?);
    let offset_minutes = match datetime.offset? {
        toml::value::Offset::Z => 0,
        toml::value::Offset::Custom { minutes } => i64::from(minutes),
    };
    let days = days_from_civil(
        i64::from(date.year),
        u32::from(date.month),
        u32::from(date.day),
    );
    let secs = days * 86_400
        + i64::from(time.hour) * 3600
        + i64::from(time.minute) * 60
        + i64::from(time.second.unwrap_or_default())
        - offset_minutes * 60;
    let secs = u64::try_from(secs).ok()?;
    Some(UNIX_EPOCH + Duration::new(secs, time.nanosecond.unwrap_or_default()))
}

/// The days from 1970-01-01 to the proleptic Gregorian date given (Howard
/// Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let month = i64::from(month);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
