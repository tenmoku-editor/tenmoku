// SPDX-License-Identifier: Apache-2.0

//! Crash and hang reports: what a panic writes, when a stalled main thread
//! is a hang, how many reports are kept, and which are still to be seen.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use gpui::{App, Context, IntoElement, Render, TestAppContext, VisualTestContext, Window};
use kiln_command::{Actor, Dispatched, Effect, Invocation};
use kiln_platform::{
    commands::{self, register_app_commands},
    crash_report::{
        self, Clock, CrashReports, HangWatchdog, Heartbeat, KEPT_REPORTS, ReportKind, WITHHELD,
    },
};
use schemars::JsonSchema;
use serde::Deserialize;

/// A folder under the system's temporary one, empty, for one test's
/// reports.
fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = format!(
        "kiln-crash-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = std::env::temp_dir().join(name);
    fs::remove_dir_all(&dir).ok();
    dir
}

/// The files in `dir`, but for hidden ones, as the folder's lock.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
        .unwrap_or_default();
    files.retain(|file| !file.file_name().unwrap().to_str().unwrap().starts_with('.'));
    files.sort();
    files
}

#[derive(Deserialize, JsonSchema)]
struct FindArgs {
    #[allow(dead_code)]
    text: String,
}

/// One test at a time sets the panic hook and panics.
static PANICS: Mutex<()> = Mutex::new(());

/// A panic on a thread writes one report with what the app was and did:
/// the version, OS and arch, where it was raised, a backtrace and the
/// commands run, by id only. Its message, formatted at run time with paths
/// and a string, is no standard library message, so it's withheld, and
/// the thread, not the main one, is left out, name and all. The hook
/// installed before it still runs, and a second panic from the same place
/// rewrites the report, counted.
#[gpui::test]
fn a_panic_writes_a_report(cx: &mut TestAppContext) {
    let _one = PANICS.lock().unwrap_or_else(PoisonError::into_inner);
    cx.update(|cx| {
        commands::init(cx, "Notes");
        register_app_commands(cx, |registry| {
            registry
                .register_with_args(
                    "notes.find",
                    "Find",
                    |_: &mut &mut App, _: &Actor, _: FindArgs| Ok(Dispatched::new(Effect::Nothing)),
                )
                .unwrap();
            registry
                .register("notes.ping", "Ping", |_: &mut &mut App, _: &Actor| {
                    Ok(Dispatched::new(Effect::Nothing))
                })
                .unwrap();
        });
        crash_report::record_commands(cx);
        let find = Invocation::of("notes.find")
            .unwrap()
            .args(serde_json::json!({ "text": "a secret phrase" }));
        commands::dispatch_app(&find, cx);
        commands::dispatch_app(&Invocation::of("notes.ping").unwrap(), cx);
    });

    // A folder stands in for the home folder, with the app's state in it.
    let home = folder();
    let state = home.join("state");
    let dir = state.join("crashes");
    // The hook before it, as the log's, still sees the panic.
    static EARLIER: AtomicUsize = AtomicUsize::new(0);
    let earlier = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        EARLIER.fetch_add(1, Ordering::SeqCst);
        earlier(info);
    }));
    crash_report::install_panic_hook(
        CrashReports::new(&dir, "1.2.3-test").with_home(Some(home.clone())),
    );
    // Twice from the same place: one report, counted.
    for _ in 0..2 {
        let (home, state) = (home.display().to_string(), state.display().to_string());
        let panicked = std::thread::Builder::new()
            .name("crashing thread".into())
            .spawn(move || {
                panic!(
                    "couldn't read {state}/x.toml, {home}/Documents/notes.txt or /etc/hosts: {:?}",
                    "a secret line"
                )
            })
            .unwrap()
            .join();
        assert!(panicked.is_err());
    }
    assert_eq!(EARLIER.load(Ordering::SeqCst), 2, "the earlier hook ran");

    let written = files(&dir);
    assert_eq!(written.len(), 1, "{written:?}");
    let name = written[0].file_name().unwrap().to_str().unwrap();
    assert!(name.ends_with("-panic.toml"), "{name}");
    let report = fs::read_to_string(&written[0]).unwrap();
    for expected in [
        "kind = \"panic\"",
        "version = \"1.2.3-test\"",
        &format!("os = \"{}\"", std::env::consts::OS),
        &format!("arch = \"{}\"", std::env::consts::ARCH),
        &format!("message = \"{WITHHELD}\"\n"),
        // `file!()` as the build has it: `kiln/crates/…` here, `crates/…` with kiln
        // on its own (scripts/check-framework-standalone.sh).
        &format!("location = \"{}:", file!().replace('\\', "/")),
        "count = 2\n",
        "uptime_ms = ",
        "    \"notes.find\",\n    \"notes.ping\",\n]",
    ] {
        assert!(report.contains(expected), "{expected:?} in:\n{report}");
    }
    let backtrace = report.split("backtrace = [").nth(1).expect("a backtrace");
    assert!(
        backtrace.contains("a_panic_writes_a_report"),
        "the backtrace has the panicking test:\n{report}"
    );
    for absent in [
        "thread =",
        "crashing thread",
        "couldn't read",
        "a secret phrase",
        "a secret line",
        "Documents",
        "notes.txt",
        "/etc/hosts",
        home.to_str().unwrap(),
    ] {
        assert!(!report.contains(absent), "{absent:?} in:\n{report}");
    }
    fs::remove_dir_all(&home).ok();
}

/// Panics on a thread named `name`, by `raise`.
fn crash_on(name: &str, raise: fn()) {
    let panicked = std::thread::Builder::new()
        .name(name.into())
        .spawn(raise)
        .unwrap()
        .join();
    assert!(panicked.is_err());
}

/// What a panic's message reads in its report: a standard library message
/// from the list, its numbers left out, or, for any other however it was
/// raised (document text formatted in, a `&'static str` given whole or by
/// `panic_any`, paths climbing out with `..` or two in one word), the
/// withheld line. No thread's name is written.
#[test]
fn panic_messages_are_named_from_the_list_or_withheld() {
    let _one = PANICS.lock().unwrap_or_else(PoisonError::into_inner);
    let home = folder();
    let dir = home.join("state").join("crashes");
    let reports = CrashReports::new(&dir, "1.2.3-test").with_home(Some(home.clone()));
    crash_report::install_panic_hook(reports.clone());
    let document = "Dear Ann, the secret plan is in the drawer.";
    let cases: [(fn(), &str); 9] = [
        (
            || {
                let v: Vec<u8> = std::hint::black_box(Vec::new());
                let _ = v[std::hint::black_box(17)];
            },
            "index out of bounds: the len is but the index is",
        ),
        (
            || {
                std::hint::black_box(None::<u8>).unwrap();
            },
            "called `Option::unwrap()` on a `None` value",
        ),
        (
            || {
                std::hint::black_box(Err::<(), _>("a secret error")).unwrap();
            },
            "called `Result::unwrap()` on an `Err` value:",
        ),
        (
            || {
                panic!(
                    "parse failed: {}",
                    "Dear Ann, the secret plan is in the drawer."
                )
            },
            WITHHELD,
        ),
        (|| panic!("a secret static message"), WITHHELD),
        (
            || std::panic::panic_any("a secret panic_any payload"),
            WITHHELD,
        ),
        (
            || {
                panic!(
                    "open {}/state/../../Documents/secret.txt",
                    std::env::temp_dir().display()
                )
            },
            WITHHELD,
        ),
        (
            || panic!("{}/state/x:/etc/passwd", std::env::temp_dir().display()),
            WITHHELD,
        ),
        (|| std::panic::panic_any(42_u32), WITHHELD),
    ];
    for (raise, _) in cases {
        crash_on("the secret thread", raise);
    }

    let messages: Vec<String> = reports
        .list()
        .iter()
        .map(|report| {
            let text = report.text().unwrap();
            assert!(!text.contains("thread ="), "{text}");
            let line = text
                .lines()
                .find(|line| line.starts_with("message = "))
                .unwrap();
            line.to_owned()
        })
        .collect();
    let expected: Vec<String> = cases
        .iter()
        .map(|(_, message)| format!("message = \"{message}\""))
        .collect();
    assert_eq!(messages, expected);
    for report in reports.list() {
        let text = report.text().unwrap();
        for absent in [
            "secret",
            document,
            "Documents",
            "passwd",
            "..",
            home.to_str().unwrap(),
        ] {
            assert!(!text.contains(absent), "{absent:?} in:\n{text}");
        }
    }
    fs::remove_dir_all(&home).ok();
}

/// Panics from one place, on a thread of its own.
fn panic_here() {
    let panicked = std::thread::spawn(|| panic!("the same place")).join();
    assert!(panicked.is_err());
}

/// A panic whose report couldn't be written leaves the next from the same
/// place reported; once that report is seen, the next is a new one.
#[test]
fn a_report_not_written_leaves_the_next_panic_reported() {
    let _one = PANICS.lock().unwrap_or_else(PoisonError::into_inner);
    let home = folder();
    fs::create_dir_all(&home).unwrap();
    let blocked = home.join("a file");
    fs::write(&blocked, "").unwrap();
    crash_report::install_panic_hook(CrashReports::new(blocked.join("crashes"), "1.2.3-test"));
    panic_here();

    let dir = home.join("crashes");
    let reports = CrashReports::new(&dir, "1.2.3-test");
    crash_report::install_panic_hook(reports.clone());
    panic_here();
    let unseen = reports.unseen();
    assert_eq!(unseen.len(), 1, "{:?}", files(&dir));
    assert!(
        unseen[0]
            .text()
            .unwrap()
            .contains(&format!("message = \"{WITHHELD}\""))
    );

    reports.mark_seen(&unseen[0]).unwrap();
    panic_here();
    assert_eq!(reports.unseen().len(), 1, "a new report after the seen one");
    assert_eq!(reports.list().len(), 2);
    fs::remove_dir_all(&home).ok();
}

/// Installed again with another folder, the hook writes a panic from a
/// place already reported to the new folder, leaving the old report be.
#[test]
fn a_hook_installed_again_reports_to_its_new_folder() {
    let _one = PANICS.lock().unwrap_or_else(PoisonError::into_inner);
    let home = folder();
    let first = CrashReports::new(home.join("first"), "1.2.3-test");
    let second = CrashReports::new(home.join("second"), "1.2.3-test");
    let crash = || {
        let panicked = std::thread::spawn(|| panic!("a place reported twice")).join();
        assert!(panicked.is_err());
    };
    crash_report::install_panic_hook(first.clone());
    crash();
    crash_report::install_panic_hook(second.clone());
    crash();
    assert_eq!(second.unseen().len(), 1, "{:?}", files(second.dir()));
    let old = first.unseen();
    assert_eq!(old.len(), 1);
    assert!(old[0].text().unwrap().contains("count = 1\n"));
    fs::remove_dir_all(&home).ok();
}

/// A clock a test moves by hand.
#[derive(Default)]
struct TestClock(AtomicU64);

impl TestClock {
    fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::SeqCst))
    }
}

/// A watched heartbeat on a test clock, and a watchdog writing to `dir`.
fn watchdog(dir: &Path) -> (Arc<TestClock>, Arc<Heartbeat>, HangWatchdog) {
    let clock = Arc::new(TestClock::default());
    let heartbeat = Arc::new(Heartbeat::new(clock.clone()));
    heartbeat.set_watching(true);
    let reports = CrashReports::new(dir, "1.2.3-test");
    let watchdog = HangWatchdog::new(reports, heartbeat.clone());
    (clock, heartbeat, watchdog)
}

/// A heartbeat 500 ms stale writes one hang report, which gets the whole
/// duration once it beats again; a 400 ms stall writes nothing.
#[test]
fn a_stalled_heartbeat_writes_one_hang_report() {
    let dir = folder();
    let (clock, heartbeat, mut watchdog) = watchdog(&dir);

    clock.advance(400);
    watchdog.poll();
    heartbeat.beat();
    watchdog.poll();
    assert!(files(&dir).is_empty(), "a 400 ms stall is no hang");

    clock.advance(499);
    watchdog.poll();
    assert!(files(&dir).is_empty(), "499 ms is no hang");
    clock.advance(1);
    watchdog.poll();
    let written = files(&dir);
    assert_eq!(written.len(), 1, "{written:?}");
    let report = fs::read_to_string(&written[0]).unwrap();
    for expected in [
        "kind = \"hang\"",
        "version = \"1.2.3-test\"",
        "thread = \"main\"",
        "duration_ms = 500\n",
        "resumed = false\n",
    ] {
        assert!(report.contains(expected), "{expected:?} in:\n{report}");
    }

    clock.advance(300);
    watchdog.poll();
    clock.advance(1200);
    watchdog.poll();
    heartbeat.beat();
    watchdog.poll();
    watchdog.poll();
    assert_eq!(files(&dir), written, "still the one report");
    let report = fs::read_to_string(&written[0]).unwrap();
    assert!(report.contains("duration_ms = 2000\n"), "{report}");
    assert!(report.contains("resumed = true\n"), "{report}");
    fs::remove_dir_all(&dir).ok();
}

/// A stall of 500 ms or more that starts and ends between two polls is
/// still a hang, reported as resumed with its whole duration.
#[test]
fn a_stall_between_polls_is_still_a_hang() {
    let dir = folder();
    let (clock, heartbeat, mut watchdog) = watchdog(&dir);
    watchdog.poll();
    clock.advance(650);
    heartbeat.beat();
    clock.advance(50);
    heartbeat.beat();
    watchdog.poll();
    let written = files(&dir);
    assert_eq!(written.len(), 1, "{written:?}");
    let report = fs::read_to_string(&written[0]).unwrap();
    assert!(report.contains("duration_ms = 650\n"), "{report}");
    assert!(report.contains("resumed = true\n"), "{report}");
    watchdog.poll();
    assert_eq!(files(&dir).len(), 1, "written once");
    fs::remove_dir_all(&dir).ok();
}

/// An open hang ends at the first beat after it, though the main thread
/// beats again and again before the watchdog next looks.
#[test]
fn the_first_beat_after_a_hang_ends_it() {
    let dir = folder();
    let (clock, heartbeat, mut watchdog) = watchdog(&dir);
    clock.advance(500);
    watchdog.poll();
    clock.advance(300);
    heartbeat.beat();
    for _ in 0..40 {
        clock.advance(100);
        heartbeat.beat();
    }
    watchdog.poll();
    let written = files(&dir);
    assert_eq!(written.len(), 1, "{written:?}");
    let report = fs::read_to_string(&written[0]).unwrap();
    assert!(report.contains("duration_ms = 800\n"), "{report}");
    assert!(report.contains("resumed = true\n"), "{report}");
    fs::remove_dir_all(&dir).ok();
}

/// A beat lands wholly before or after the watchdog's look, never in
/// between: a beat ending a stall just before a poll is one hang,
/// resumed, with no second one opened from the beat before it; one just
/// after the poll that opened a hang ends that hang and isn't written
/// again; and one just short of a hang leaves none.
#[test]
fn beats_on_either_side_of_a_look_make_one_hang() {
    let dir = folder();
    let (clock, heartbeat, mut watchdog) = watchdog(&dir);
    // Just before: the stall ended, then the look.
    clock.advance(600);
    heartbeat.beat();
    watchdog.poll();
    watchdog.poll();
    let written = files(&dir);
    assert_eq!(written.len(), 1, "{written:?}");
    let report = fs::read_to_string(&written[0]).unwrap();
    assert!(report.contains("duration_ms = 600\n"), "{report}");
    assert!(report.contains("resumed = true\n"), "{report}");

    // Just after: the look opened the hang, then the stall ended.
    clock.advance(500);
    watchdog.poll();
    heartbeat.beat();
    watchdog.poll();
    watchdog.poll();
    let written = CrashReports::new(&dir, "1.2.3-test").list();
    assert_eq!(written.len(), 2, "{written:?}");
    // The newer, in the folder's order: by time, then sequence.
    let report = written[1].text().unwrap();
    assert!(report.contains("duration_ms = 500\n"), "{report}");
    assert!(report.contains("resumed = true\n"), "{report}");

    // Just short: a beat at 499 ms, then a look at 500.
    clock.advance(499);
    heartbeat.beat();
    clock.advance(1);
    watchdog.poll();
    assert_eq!(files(&dir).len(), 2);
    fs::remove_dir_all(&dir).ok();
}

/// What the watchdog logs, for a test to see every report it writes, even
/// those the 20-report cap removes later.
struct Logged;

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl log::Log for Logged {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        LOGGED.lock().unwrap().push(record.args().to_string());
    }

    fn flush(&self) {}
}

/// More than 20 distinct stalls, written late and some only after failing,
/// each get a report of their own, with their own start and duration;
/// nothing is folded or dropped before it's written, and the folder keeps
/// the newest 20 written.
// Unwritable by its permissions, which Windows doesn't have.
#[cfg(unix)]
#[test]
fn every_stall_gets_its_own_report_however_late() {
    use std::os::unix::fs::PermissionsExt;

    if log::set_logger(&Logged).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
    let dir = folder();
    let (clock, heartbeat, mut watchdog) = watchdog(&dir);
    // Stalls of 7001 ms, 7002 ms and so on, each told apart by its length.
    let mut stalls = 7001..;
    let mut stall = |count: usize| {
        for _ in 0..count {
            clock.advance(stalls.next().unwrap());
            heartbeat.beat();
        }
    };
    stall(5);
    watchdog.poll();
    assert_eq!(files(&dir).len(), 5);

    // The folder can't be written: these wait, through two polls.
    let writable = fs::metadata(&dir).unwrap().permissions();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    stall(12);
    watchdog.poll();
    stall(10);
    watchdog.poll();
    let waited = files(&dir).len();
    fs::set_permissions(&dir, writable).unwrap();
    assert_eq!(waited, 5, "a read-only folder took a report");

    watchdog.poll();
    let written: Vec<u64> = LOGGED
        .lock()
        .unwrap()
        .iter()
        .filter_map(|line| {
            let ms = line
                .strip_prefix("the main thread didn't run for ")?
                .strip_suffix(" ms")?;
            ms.parse().ok().filter(|ms| (7001..8000).contains(ms))
        })
        .collect();
    assert_eq!(written, (7001..=7027).collect::<Vec<u64>>());

    let reports = CrashReports::new(&dir, "1.2.3-test").list();
    let texts: Vec<String> = reports
        .iter()
        .map(|report| report.text().unwrap())
        .collect();
    let field = |text: &str, key: &str| -> String {
        text.lines()
            .find_map(|line| line.strip_prefix(key))
            .unwrap_or_else(|| panic!("no {key} in {text}"))
            .to_owned()
    };
    let durations: Vec<String> = texts
        .iter()
        .map(|text| field(text, "duration_ms = "))
        .collect();
    let newest: Vec<String> = (7008..=7027).map(|n: u32| n.to_string()).collect();
    assert_eq!(durations, newest);
    let starts: Vec<String> = texts.iter().map(|text| field(text, "time = ")).collect();
    assert!(
        starts.windows(2).all(|pair| pair[0] < pair[1]),
        "{starts:#?}"
    );
    assert!(texts.iter().all(|text| text.contains("resumed = true\n")));
    fs::remove_dir_all(&dir).ok();
}

/// An open hang ends at its own stall's end even with more stalls ended
/// behind it before the watchdog looks again.
#[test]
fn an_open_hang_ends_at_its_own_stall_behind_a_backlog() {
    let dir = folder();
    let (clock, heartbeat, mut watchdog) = watchdog(&dir);
    clock.advance(500);
    watchdog.poll();
    clock.advance(200);
    heartbeat.beat();
    for _ in 0..18 {
        clock.advance(600);
        heartbeat.beat();
    }
    watchdog.poll();
    let reports = CrashReports::new(&dir, "1.2.3-test").list();
    assert_eq!(reports.len(), 19, "{reports:?}");
    let open = reports[0].text().unwrap();
    assert!(open.contains("duration_ms = 700\n"), "{open}");
    assert!(open.contains("resumed = true\n"), "{open}");
    for report in &reports[1..] {
        let text = report.text().unwrap();
        assert!(text.contains("duration_ms = 600\n"), "{text}");
    }
    fs::remove_dir_all(&dir).ok();
}

/// While unwatched, with no window open or the app inactive, a stall is
/// no hang.
#[test]
fn an_unwatched_stall_writes_nothing() {
    let dir = folder();
    let (clock, heartbeat, mut watchdog) = watchdog(&dir);
    heartbeat.set_watching(false);
    clock.advance(5000);
    watchdog.poll();
    assert!(files(&dir).is_empty());
}

/// An open hang's report marked seen goes on being updated where it now
/// is, with no unseen copy made again.
#[test]
fn an_open_hang_marked_seen_is_updated_where_it_is() {
    let dir = folder();
    let (clock, heartbeat, mut watchdog) = watchdog(&dir);
    clock.advance(500);
    watchdog.poll();
    let reports = CrashReports::new(&dir, "1.2.3-test");
    let seen = reports.mark_seen(&reports.unseen()[0]).unwrap();

    clock.advance(1500);
    watchdog.poll();
    heartbeat.beat();
    watchdog.poll();
    assert!(reports.unseen().is_empty(), "{:?}", files(&dir));
    assert_eq!(reports.list(), std::slice::from_ref(&seen));
    let report = seen.text().unwrap();
    assert!(report.contains("duration_ms = 2000\n"), "{report}");
    assert!(report.contains("resumed = true\n"), "{report}");
    fs::remove_dir_all(&dir).ok();
}

/// Marked seen while the watchdog rewrites it, an open hang's report is
/// still one report, seen.
#[test]
fn marking_seen_while_the_watchdog_writes_leaves_one_report() {
    let dir = folder();
    let (clock, _heartbeat, mut watchdog) = watchdog(&dir);
    clock.advance(500);
    watchdog.poll();
    let reports = CrashReports::new(&dir, "1.2.3-test");
    let report = reports.unseen().remove(0);
    let writing = std::thread::spawn(move || {
        for _ in 0..300 {
            clock.advance(1000);
            watchdog.poll();
        }
    });
    std::thread::sleep(Duration::from_millis(5));
    reports.mark_seen(&report).unwrap();
    writing.join().unwrap();
    assert!(reports.unseen().is_empty(), "{:?}", files(&dir));
    assert_eq!(reports.list().len(), 1, "{:?}", files(&dir));
    fs::remove_dir_all(&dir).ok();
}

/// A window's root view.
struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

/// An unwatched heartbeat on a test clock that the app's main thread
/// beats, a watchdog writing to `dir`, and a window watched for
/// activation, deactivated.
fn watched_window<'a>(
    dir: &Path,
    cx: &'a mut TestAppContext,
) -> (
    Arc<TestClock>,
    Arc<Heartbeat>,
    HangWatchdog,
    &'a mut VisualTestContext,
) {
    let clock = Arc::new(TestClock::default());
    let heartbeat = Arc::new(Heartbeat::new(clock.clone()));
    let watchdog = HangWatchdog::new(CrashReports::new(dir, "1.2.3-test"), heartbeat.clone());
    cx.update(|cx| crash_report::start_heartbeat(heartbeat.clone(), cx));
    let (_, cx) = cx.add_window_view(|window, cx| {
        crash_report::watch_window_activation(window, cx);
        Blank
    });
    cx.run_until_parked();
    cx.deactivate_window();
    (clock, heartbeat, watchdog, cx)
}

/// Activating a window watches the main thread at once, beating it then:
/// a stall that starts right after, before the heartbeat's own task runs
/// again, is a hang.
#[gpui::test]
fn activating_a_window_watches_at_once(cx: &mut TestAppContext) {
    let dir = folder();
    let (clock, heartbeat, mut watchdog, cx) = watched_window(&dir, cx);
    assert!(!heartbeat.watching(), "no window is active");
    clock.advance(5000);
    watchdog.poll();
    assert!(files(&dir).is_empty(), "an inactive app's stall is no hang");

    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(heartbeat.watching());
    assert_eq!(heartbeat.stale(), Duration::ZERO, "activating beats");
    clock.advance(499);
    watchdog.poll();
    assert!(files(&dir).is_empty());
    clock.advance(1);
    watchdog.poll();
    assert_eq!(files(&dir).len(), 1, "the stall after activating is a hang");

    cx.deactivate_window();
    assert!(!heartbeat.watching(), "deactivated, no longer watched");
    fs::remove_dir_all(&dir).ok();
}

/// While the main thread is busy with keystrokes and frames, which beat
/// it, for longer than a hang, there's no hang, though the heartbeat's own
/// task never runs; once they stop, there is.
#[gpui::test]
fn keystrokes_and_frames_beat_the_main_thread(cx: &mut TestAppContext) {
    let dir = folder();
    let (clock, heartbeat, mut watchdog, cx) = watched_window(&dir, cx);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(heartbeat.watching());

    for _ in 0..10 {
        clock.advance(300);
        cx.simulate_keystrokes("a");
        watchdog.poll();
    }
    for _ in 0..10 {
        clock.advance(300);
        // What the host calls after each frame.
        cx.update(|_, cx| crash_report::beat(cx));
        watchdog.poll();
    }
    assert!(files(&dir).is_empty(), "6 s of work is no hang");
    clock.advance(500);
    watchdog.poll();
    assert_eq!(files(&dir).len(), 1);
    fs::remove_dir_all(&dir).ok();
}

/// Past 20 reports the oldest go; the unseen are listed oldest first, and
/// one marked seen is still kept but no longer listed.
#[test]
fn twenty_reports_are_kept_and_read_until_seen() {
    let dir = folder();
    fs::create_dir_all(&dir).unwrap();
    for n in 0..KEPT_REPORTS {
        let name = format!("2000-01-01T00-00-{n:02}.000Z-panic.toml");
        fs::write(dir.join(name), "kind = \"panic\"\n").unwrap();
    }
    fs::write(dir.join("notes.txt"), "not a report").unwrap();
    let (clock, _heartbeat, mut watchdog) = watchdog(&dir);
    clock.advance(500);
    watchdog.poll();

    let reports = CrashReports::new(&dir, "1.2.3-test");
    let unseen = reports.unseen();
    assert_eq!(unseen.len(), KEPT_REPORTS);
    assert!(!dir.join("2000-01-01T00-00-00.000Z-panic.toml").exists());
    assert!(dir.join("2000-01-01T00-00-01.000Z-panic.toml").exists());
    assert!(dir.join("notes.txt").exists(), "only reports are removed");
    assert_eq!(unseen[0].kind, ReportKind::Panic);
    assert_eq!(
        unseen[0].path,
        dir.join("2000-01-01T00-00-01.000Z-panic.toml")
    );
    let newest = unseen.last().unwrap();
    assert_eq!(newest.kind, ReportKind::Hang);
    assert!(newest.text().unwrap().contains("kind = \"hang\""));

    let seen = reports.mark_seen(&unseen[0]).unwrap();
    assert!(seen.seen);
    assert_eq!(seen.text().unwrap(), "kind = \"panic\"\n");
    let unseen = reports.unseen();
    assert_eq!(unseen.len(), KEPT_REPORTS - 1);
    assert!(!unseen.contains(&seen));
    assert_eq!(reports.list().len(), KEPT_REPORTS, "a seen report is kept");
    assert_eq!(reports.list()[0], seen, "and still the oldest");
    fs::remove_dir_all(&dir).ok();
}
