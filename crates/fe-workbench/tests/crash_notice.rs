// SPDX-License-Identifier: Apache-2.0

//! "Tenmoku quit unexpectedly" (T2122 §4, part 2): an unseen crash or hang
//! report in the state folder's `crashes/` gives one toast at launch, with
//! Report on GitHub… and Dismiss. Either answer marks it seen; Report on
//! GitHub… opens the repository's new-issue page, filled in from the report,
//! cut to fit, holding none of the file's other text and no home-folder
//! path, and naming the newest Tenmoku `.ips` written since. Reports over
//! 30 days old aren't offered.

mod support;

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use fe_test_support::draw_refreshed;
use fe_ui::{Role, nodes};
use fe_workbench::{ConfigDirOverride, CrashNotice, MAX_URL, Workbench, offer_crash_report};
use gpui::{Modifiers, TestAppContext, VisualContext as _, VisualTestContext, WindowHandle};
use kiln_platform::crash_report::{CrashReports, STD_MESSAGES, WITHHELD};

const NEW_ISSUE: &str = "https://github.com/tenmoku-editor/tenmoku/issues/new?";
const REPORT: &str = "toast-choice-0-0";
const DISMISS: &str = "toast-choice-0-1";
const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(24 * 3600);

/// What the notice showed in the file manager, since it was made.
static REVEALED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// A home folder with the state folder in it, and a folder of the system's
/// crash reports.
struct Folders {
    _dir: tempfile::TempDir,
    home: PathBuf,
    crashes: PathBuf,
    diagnostics: PathBuf,
}

impl Folders {
    fn new() -> Self {
        Self::state(".local/state/tenmoku")
    }

    /// The same, the state folder `state` in the home folder.
    fn state(state: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let crashes = home.join(state).join("crashes");
        let diagnostics = home.join("Library/Logs/DiagnosticReports");
        fs::create_dir_all(&crashes).unwrap();
        fs::create_dir_all(&diagnostics).unwrap();
        Self {
            _dir: dir,
            home,
            crashes,
            diagnostics,
        }
    }

    fn notice(&self) -> CrashNotice {
        REVEALED.lock().unwrap().clear();
        CrashNotice::new(CrashReports::new(&self.crashes, "0.0.0"))
            .with_home(Some(self.home.clone()))
            .with_diagnostic_reports(Some(self.diagnostics.clone()))
            .with_reveal(|path, _| REVEALED.lock().unwrap().push(path.to_owned()))
    }

    /// Writes a report, `kind` (`panic` or `hang`), written `ago`, its
    /// fields `fields` after the head the app writes.
    fn report(&self, kind: &str, ago: Duration, fields: &str) -> PathBuf {
        self.report_named(kind, ago, ago, fields)
    }

    /// The same, named for `named_ago` and saying it was written
    /// `ago`, as a report rewritten by a later panic is.
    fn report_named(
        &self,
        kind: &str,
        named_ago: Duration,
        ago: Duration,
        fields: &str,
    ) -> PathBuf {
        let name = rfc3339(SystemTime::now() - named_ago).replace(':', "-");
        let time = rfc3339(SystemTime::now() - ago);
        let path = (self.crashes).join(format!("{name}-{kind}.toml"));
        let head = format!(
            "kind = \"{kind}\"\nversion = \"1.2.3\"\nos = \"macos\"\narch = \"aarch64\"\n\
             time = \"{time}\"\nuptime_ms = 5000\n"
        );
        fs::write(&path, head + fields).unwrap();
        path
    }

    /// A system crash report named `name`, written `ago`.
    fn ips(&self, name: &str, ago: Duration) {
        let path = self.diagnostics.join(name);
        fs::write(&path, "{}").unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - ago).unwrap();
    }

    /// The names in the crashes folder, but its lock.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = (fs::read_dir(&self.crashes).unwrap())
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort();
        names
    }
}

/// A panic report's fields: the message, location, commands and backtrace
/// the hook writes, with the hook's own frames first.
fn panic_fields(message: &str) -> String {
    format!(
        r#"thread = "main"
message = "{message}"
location = "crates/fe-workbench/src/pane.rs:120:9"
count = 1
commands = [
    "editor.save",
    "pane.split_right",
]
backtrace = [
    "   0: std::backtrace::Backtrace::force_capture",
    "             at std/src/backtrace.rs:312:9",
    "   1: kiln_platform::crash_report::write_panic",
    "             at kiln/crates/kiln-platform/src/crash_report.rs:765:21",
    "   2: std::panicking::panic_with_hook",
    "   3: core::panicking::panic_fmt",
    "   4: core::option::unwrap_failed",
    "             at core/src/option.rs:2015:5",
    "   5: fe_workbench::pane::Pane::split",
    "             at crates/fe-workbench/src/pane.rs:120:9",
    "   6: main",
]
"#
    )
}

fn setup(cx: &mut TestAppContext) -> (WindowHandle<Workbench>, &mut VisualTestContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
        cx.set_global(ConfigDirOverride(None));
    });
    let (_, vcx) = support::window(cx, None);
    let window = vcx.window_handle().downcast::<Workbench>().unwrap();
    draw_refreshed(vcx);
    (window, vcx)
}

/// Offers what `folders` holds in `window`, and returns the toasts' texts.
fn offer(
    folders: &Folders,
    window: WindowHandle<Workbench>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let notice = folders.notice();
    cx.update(|_, cx| offer_crash_report(window, notice, cx));
    cx.run_until_parked();
    draw_refreshed(cx);
    toasts(cx)
}

fn toasts(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, cx| nodes(window, cx))
        .into_iter()
        .filter(|node| node.role == Role::Alert)
        .map(|node| node.label.to_string())
        .collect()
}

/// The labels of the buttons in the window.
fn buttons(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, cx| nodes(window, cx))
        .into_iter()
        .filter(|node| node.role == Role::Button)
        .map(|node| node.label.to_string())
        .collect()
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
    draw_refreshed(cx);
}

/// Offers `folders`' newest report, clicks Report on GitHub…, and returns
/// the URL opened.
fn reported(folders: &Folders, cx: &mut TestAppContext) -> String {
    let (window, vcx) = setup(cx);
    assert_eq!(offer(folders, window, vcx).len(), 1);
    click(REPORT, vcx);
    vcx.opened_url().expect("a URL opened")
}

/// The URL's title and body, decoded.
fn query(url: &str) -> (String, String) {
    let query = url.strip_prefix(NEW_ISSUE).expect("the new-issue page");
    let mut title = None;
    let mut body = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap();
        let value = decode(value);
        match key {
            "title" => title = Some(value),
            "body" => body = Some(value),
            other => panic!("unexpected {other}"),
        }
    }
    (title.unwrap(), body.unwrap())
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            out.push(u8::from_str_radix(&text[at + 1..at + 3], 16).unwrap());
            at += 3;
        } else {
            assert!(
                bytes[at].is_ascii_alphanumeric() || b"-_.~".contains(&bytes[at]),
                "{text}"
            );
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// C1: an unseen panic report gives one toast, Tenmoku quit unexpectedly,
/// with Report on GitHub… and Dismiss; Dismiss marks it seen, opens
/// nothing, and it isn't offered again.
#[gpui::test]
fn a_panic_report_is_offered_once_and_dismiss_marks_it_seen(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    let message = STD_MESSAGES[0];
    folders.report("panic", HOUR, &panic_fields(message));
    let (window, vcx) = setup(cx);
    let toasts = offer(&folders, window, vcx);
    assert_eq!(toasts, ["Tenmoku quit unexpectedly"]);
    let buttons = buttons(vcx);
    assert!(
        buttons.iter().any(|b| b == "Report on GitHub…"),
        "{buttons:?}"
    );
    assert!(buttons.iter().any(|b| b == "Dismiss"), "{buttons:?}");
    click(DISMISS, vcx);
    assert!(self::toasts(vcx).is_empty(), "the toast went");
    assert_eq!(vcx.opened_url(), None, "Dismiss opens nothing");
    let names = folders.names();
    assert_eq!(names.len(), 1);
    assert!(names[0].ends_with("-panic.seen.toml"), "{names:?}");
    assert!(offer(&folders, window, vcx).is_empty(), "not offered again");
}

/// C1: a hang report's toast says Tenmoku stopped responding; Report on
/// GitHub… marks it seen too, and it isn't offered again.
#[gpui::test]
fn a_hang_report_is_offered_and_report_marks_it_seen(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    folders.report(
        "hang",
        HOUR,
        "thread = \"main\"\nstalled_after_ms = 500\nduration_ms = 5000\nresumed = true\n\
         commands = [\n    \"editor.save\",\n]\n",
    );
    let (window, vcx) = setup(cx);
    assert_eq!(offer(&folders, window, vcx), ["Tenmoku stopped responding"]);
    click(REPORT, vcx);
    let url = vcx.opened_url().expect("a URL opened");
    let (title, body) = query(&url);
    assert_eq!(title, "Hang: the main thread stopped for 5 seconds");
    assert!(body.contains("- Stopped for 5 seconds"), "{body}");
    assert!(body.contains("`editor.save`"), "{body}");
    assert!(folders.names()[0].ends_with("-hang.seen.toml"));
    assert!(offer(&folders, window, vcx).is_empty(), "not offered again");
}

/// A hang the app came back from within 5 seconds is no reason to say it
/// stopped responding: it isn't offered, nor hides an older report that is.
/// One it never came back from is offered, however short.
#[gpui::test]
fn a_brief_hang_is_not_offered(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    folders.report("hang", HOUR, "duration_ms = 4999\nresumed = true\n");
    let (window, vcx) = setup(cx);
    let toasts = offer(&folders, window, vcx);
    assert!(toasts.is_empty(), "assertion: a brief hang gave {toasts:?}");
    folders.report("panic", 2 * HOUR, &panic_fields(STD_MESSAGES[0]));
    assert_eq!(offer(&folders, window, vcx), ["Tenmoku quit unexpectedly"]);
    click(DISMISS, vcx);
    folders.report("hang", HOUR / 2, "duration_ms = 600\nresumed = false\n");
    assert_eq!(offer(&folders, window, vcx), ["Tenmoku stopped responding"]);
}

/// C1: with several unseen reports there's one toast, for the newest, and
/// answering it marks them all seen.
#[gpui::test]
fn several_reports_give_one_toast(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    folders.report("panic", 2 * HOUR, &panic_fields(STD_MESSAGES[0]));
    folders.report("hang", HOUR, "duration_ms = 900\n");
    let (window, vcx) = setup(cx);
    assert_eq!(offer(&folders, window, vcx), ["Tenmoku stopped responding"]);
    click(DISMISS, vcx);
    let names = folders.names();
    assert!(
        names.iter().all(|name| name.ends_with(".seen.toml")),
        "{names:?}"
    );
    assert!(offer(&folders, window, vcx).is_empty());
}

/// C2: Report on GitHub… opens the new-issue page with a title and body
/// from what the app's data proves of the report: the version, OS, arch,
/// message and last command ids, and where the full report is, by `~`.
/// Nothing else of the file's text is in it, its location and stack
/// included, nor the home folder.
#[gpui::test]
fn report_opens_a_prefilled_issue(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    let home = folders.home.to_str().unwrap().to_owned();
    let message = STD_MESSAGES[0];
    // Text the hook never writes: an argument where an id goes, a field of
    // its own, and the home folder.
    let notes = toml::Value::String(format!("document text {home}/notes.txt"));
    let fields = panic_fields(message).replace(
        "    \"pane.split_right\",\n",
        &format!(
            "    \"pane.split_right\",\n    \"find secret words\",\n]\nnotes = {notes}\nother = [\n"
        ),
    );
    let path = folders.report("panic", HOUR, &fields);
    let url = reported(&folders, cx);
    assert!(url.len() <= MAX_URL);
    let (title, body) = query(&url);
    assert_eq!(title, format!("Crash: {message}"));
    for part in [
        "What were you doing when it happened?",
        "- Version: 1.2.3",
        "- OS: macos (aarch64)",
        &format!("- Message: {message}"),
        "### Last commands\n\n`editor.save`, `pane.split_right`\n",
    ] {
        assert!(body.contains(part), "{part:?} in {body}");
    }
    let seen = path
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .replace(".toml", ".seen.toml");
    let relative = folders
        .crashes
        .strip_prefix(&folders.home)
        .unwrap()
        .join(seen);
    let full = format!(
        "is in `{}`. Attach it",
        Path::new("~").join(relative).display()
    );
    assert!(body.contains(&full), "{body}");
    for absent in [
        "secret",
        "document text",
        "notes.txt",
        "pane.rs",
        "Pane::split",
        "unwrap_failed",
        "write_panic",
        home.as_str(),
    ] {
        assert!(!body.contains(absent), "{absent:?} in {body}");
        assert!(!title.contains(absent), "{absent:?} in {title}");
    }
    assert!(!url.contains(&home) && !url.contains("home%2F"), "{url}");
    assert!(
        REVEALED.lock().unwrap().is_empty(),
        "its path is in the issue"
    );
}

/// C2: a message that isn't one of the standard library's, as the hook
/// would never write, reads as withheld.
#[gpui::test]
fn an_edited_message_is_withheld(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    folders.report("panic", HOUR, &panic_fields("contents of my diary"));
    let (title, body) = query(&reported(&folders, cx));
    assert_eq!(title, format!("Crash: {WITHHELD}"));
    assert!(
        !body.contains("diary") && !title.contains("diary"),
        "{body}"
    );
}

/// C2 (review k1bw7w F1, 0khvnc F1): a hand-edited report whose location
/// and frames hold identifier-shaped text, and whose version, OS and arch
/// hold a sentence, puts none of it in the URL: the location and stack are
/// never in it, and the other fields read as unreadable.
#[gpui::test]
fn a_hand_edited_location_and_stack_stay_out(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    let text = "Dear diary, today I wrote my password";
    let fields = format!(
        r#"message = "{message}"
location = "private_password.rs:1:1"
commands = [
    "editor.save",
    "{text}",
]
backtrace = [
    "   0: private::password",
    "             at private_password.rs:12:5",
    "   1: fe_workbench::secret_notes::read",
    "             at crates/fe-workbench/src/secret_notes.rs:120:9",
    "   2: {text}",
]
"#,
        message = STD_MESSAGES[0]
    );
    let path = folders.report("panic", HOUR, &fields);
    let edited = fs::read_to_string(&path)
        .unwrap()
        .replace(
            "version = \"1.2.3\"",
            &format!("version = \"1.2.3 {text}\""),
        )
        .replace("os = \"macos\"", &format!("os = \"{text}\""))
        .replace("arch = \"aarch64\"", "arch = \"diary\\nentry\"");
    fs::write(&path, edited).unwrap();
    let url = reported(&folders, cx);
    let (title, body) = query(&url);
    for absent in [
        "private",
        "password",
        "secret",
        "diary",
        "Diary",
        ".rs",
        "fe_workbench",
        "Location",
        "Top of the stack",
    ] {
        assert!(!body.contains(absent), "{absent:?} in {body}");
        assert!(!title.contains(absent), "{absent:?} in {title}");
    }
    for kept in [
        "- Version: (unreadable)",
        "- OS: (unreadable) ((unreadable))",
        "### Last commands\n\n`editor.save`\n",
    ] {
        assert!(body.contains(kept), "{kept:?} in {body}");
    }
    assert_eq!(title, format!("Crash: {}", STD_MESSAGES[0]));
}

/// C2 (review 0khvnc F1): text shaped as each field is, a word where a
/// platform's name goes, a pre-release of its own, an id no command has,
/// is left out: the OS and arch are the standard library's names, the
/// version numbers, and each command one the app registers.
#[gpui::test]
fn text_shaped_as_a_field_is_left_out_where_the_app_knows_the_values(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    let fields = format!(
        "message = \"{}\"\ncommands = [\n    \"editor.save\",\n    \"private.password\",\n    \"private_password\",\n    \"editor..save\",\n]\n",
        STD_MESSAGES[0]
    );
    let path = folders.report("panic", HOUR, &fields);
    let edited = fs::read_to_string(&path)
        .unwrap()
        .replace(
            "version = \"1.2.3\"",
            "version = \"1.2.3-private_password\"",
        )
        .replace("os = \"macos\"", "os = \"private_password\"")
        .replace("arch = \"aarch64\"", "arch = \"private\"");
    fs::write(&path, edited).unwrap();
    let (title, body) = query(&reported(&folders, cx));
    assert!(
        !body.contains("private") && !title.contains("private"),
        "{body}"
    );
    assert!(body.contains("- Version: (unreadable)"), "{body}");
    assert!(body.contains("- OS: (unreadable) ((unreadable))"), "{body}");
    assert!(
        body.contains("### Last commands\n\n`editor.save`"),
        "{body}"
    );
}

/// C2: a version as the app numbers them, a release or a pre-release, is
/// kept.
#[gpui::test]
fn a_pre_release_version_is_kept(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    let path = folders.report("panic", HOUR, &panic_fields(STD_MESSAGES[0]));
    let edited = fs::read_to_string(&path)
        .unwrap()
        .replace("version = \"1.2.3\"", "version = \"0.4.0-preview.4\"");
    fs::write(&path, edited).unwrap();
    let (_, body) = query(&reported(&folders, cx));
    assert!(body.contains("- Version: 0.4.0-preview.4\n"), "{body}");
}

/// C1 (review F2): a panic raised again rewrites its earlier report, name
/// and all, with the later time; the newest by that time is offered, so a
/// report named earlier but rewritten since wins over one named between.
#[gpui::test]
fn a_rewritten_report_is_the_newest_by_its_time(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    folders.report_named("panic", 3 * HOUR, HOUR / 4, &panic_fields(STD_MESSAGES[0]));
    folders.report("hang", 2 * HOUR, "duration_ms = 900\n");
    let (window, vcx) = setup(cx);
    assert_eq!(offer(&folders, window, vcx), ["Tenmoku quit unexpectedly"]);
    click(DISMISS, vcx);
    let names = folders.names();
    assert!(
        names.iter().all(|name| name.ends_with(".seen.toml")),
        "{names:?}"
    );
}

// Not on macOS: its 1024-byte PATH_MAX keeps a real state folder too short
// for the issue URL to overflow MAX_URL, and these fixtures can't be made there.
/// The app's own command ids, longest first.
#[cfg(not(target_os = "macos"))]
fn long_command_ids(count: usize) -> Vec<String> {
    let mut ids: Vec<String> = (fe_workbench::command_list().iter())
        .map(|meta| meta.id.to_string())
        .collect();
    ids.sort_by_key(|id| std::cmp::Reverse(id.len()));
    ids.truncate(count);
    assert_eq!(ids.len(), count);
    ids
}

/// A report folder `depth` folders deep, each named with 50 CJK characters
/// (450 bytes once percent-encoded), and a panic report in it naming
/// `commands`.
#[cfg(not(target_os = "macos"))]
fn deep_report(depth: usize, commands: &[String]) -> Folders {
    let name = "漢".repeat(50);
    let state: Vec<&str> = std::iter::repeat_n(name.as_str(), depth).collect();
    let folders = Folders::state(&state.join("/"));
    let commands: String = (commands.iter())
        .map(|id| format!("    \"{id}\",\n"))
        .collect();
    folders.report(
        "panic",
        HOUR,
        &format!(
            "message = \"{}\"\ncommands = [\n{commands}]\n",
            STD_MESSAGES[0]
        ),
    );
    folders
}

/// C2: only the last 20 command ids are named, and when the URL wouldn't
/// fit 8 KB the oldest of those go first; what's kept still says where the
/// full report is, whole.
#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn the_oldest_commands_are_cut_to_fit(cx: &mut TestAppContext) {
    let ids = long_command_ids(50);
    let folders = deep_report(DEEP_FOR_COMMANDS, &ids);
    let _serial = support::serially(&folders.home.join("state"), None);
    let url = reported(&folders, cx);
    assert!(url.len() <= MAX_URL, "{}", url.len());
    let (_, body) = query(&url);
    assert!(body.contains("- Version: 1.2.3"), "{body}");
    assert!(
        body.contains("-panic.seen.toml`. Attach it"),
        "the path whole: {body}"
    );
    let (_, named) = body
        .split_once("### Last commands\n\n")
        .expect("commands named");
    let named: Vec<&str> = named.trim_end().split(", ").collect();
    let last: Vec<String> = ids[30..].iter().map(|id| format!("`{id}`")).collect();
    assert!(named.len() < 20, "some cut: {}", url.len());
    assert!(!named.is_empty(), "the newest kept: {body}");
    assert_eq!(named, last[20 - named.len()..], "the newest kept, in order");
}

/// How deep [`the_oldest_commands_are_cut_to_fit`]'s folder is: deep enough
/// that the 20 commands don't all fit, not so deep that none do.
#[cfg(not(target_os = "macos"))]
const DEEP_FOR_COMMANDS: usize = 16;

/// C2, C3 (review vhv8hr F4, pmxv59 F4): a custom state folder so long
/// that its path alone wouldn't fit still names both files to attach
/// whole, the report and the `.ips`, by their names, with the last
/// commands; the report is shown in the file manager, where its path is
/// (as `TENMOKU_STATE_DIR` or `XDG_STATE_HOME` may put it anywhere), and
/// the issue says so.
#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn a_long_report_path_names_both_files_whole(cx: &mut TestAppContext) {
    let ids = long_command_ids(20);
    let folders = deep_report(18, &ids);
    let _serial = support::serially(&folders.home.join("state"), None);
    let ips = "Tenmoku-2026-12-01-103000.ips";
    folders.ips(ips, HOUR / 2);
    let path = folders.names().pop().unwrap();
    let seen = path.replace(".toml", ".seen.toml");
    let url = reported(&folders, cx);
    assert!(url.len() <= MAX_URL, "{}", url.len());
    let (_, body) = query(&url);
    for part in [
        format!("is `{seen}`, which Tenmoku has shown in your file manager."),
        format!("macOS also saved `{ips}`, in ~/Library/Logs/DiagnosticReports."),
        "- Version: 1.2.3".to_owned(),
    ] {
        assert!(body.contains(&part), "{part:?} in {body}");
    }
    assert!(!body.contains("漢"), "the folder isn't spelled out: {body}");
    let named: Vec<String> = ids.iter().map(|id| format!("`{id}`")).collect();
    assert!(body.contains(&named.join(", ")), "the commands: {body}");
    assert_eq!(
        *REVEALED.lock().unwrap(),
        [folders.crashes.join(&seen)],
        "the report, where it is, shown"
    );
}

/// C3: the body names the newest Tenmoku `.ips` written since the report,
/// by `~`, and none written before it or by another app.
#[gpui::test]
fn the_newest_ips_since_the_report_is_named(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    folders.report("panic", 2 * HOUR, &panic_fields(STD_MESSAGES[0]));
    folders.ips("Tenmoku-2026-12-01-090000.ips", 3 * HOUR);
    folders.ips("Tenmoku-2026-12-01-100000.ips", HOUR);
    folders.ips("Tenmoku-2026-12-01-103000.ips", HOUR / 2);
    folders.ips("Other-2026-12-01-110000.ips", HOUR / 4);
    folders.ips("Tenmoku-2026-12-01-110000.txt", HOUR / 4);
    let (_, body) = query(&reported(&folders, cx));
    let ips = Path::new("~")
        .join("Library/Logs/DiagnosticReports")
        .join("Tenmoku-2026-12-01-103000.ips");
    let named = format!("macOS also saved `{}`", ips.display());
    assert!(body.contains(&named), "{body}");
    assert_eq!(body.matches(".ips").count(), 1, "{body}");
}

/// C3: with no `.ips` since the report, or no folder to look in, the body
/// names none.
#[gpui::test]
fn no_ips_since_the_report_names_none(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    folders.report("panic", HOUR, &panic_fields(STD_MESSAGES[0]));
    folders.ips("Tenmoku-2026-12-01-090000.ips", 3 * HOUR);
    let (_, body) = query(&reported(&folders, cx));
    assert!(!body.contains(".ips"), "{body}");
}

/// C4: a report over 30 days old isn't offered, nor marked seen; one just
/// under is.
#[gpui::test]
fn reports_over_thirty_days_old_are_not_offered(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    folders.report("panic", 31 * DAY, &panic_fields(STD_MESSAGES[0]));
    let (window, vcx) = setup(cx);
    assert!(offer(&folders, window, vcx).is_empty());
    assert!(!folders.names()[0].ends_with(".seen.toml"));
    folders.report("hang", 29 * DAY, "duration_ms = 900\n");
    assert_eq!(offer(&folders, window, vcx), ["Tenmoku stopped responding"]);
}

/// No report, or only seen ones: no toast.
#[gpui::test]
fn nothing_unseen_offers_nothing(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    let path = folders.report("panic", HOUR, &panic_fields(STD_MESSAGES[0]));
    let (window, vcx) = setup(cx);
    fs::rename(&path, path.with_extension("seen.toml")).unwrap();
    assert!(offer(&folders, window, vcx).is_empty());
    fs::remove_dir_all(&folders.crashes).unwrap();
    assert!(offer(&folders, window, vcx).is_empty());
}

/// A report this run writes after the notice was made, at launch, as a
/// stall while the first window opens would, isn't offered by it: not one
/// written within the same millisecond, nor one whose time says it's older
/// (review vhv8hr F5). Only the reports in the folder when it was made are.
#[gpui::test]
fn a_report_written_after_the_notice_was_made_is_not_offered(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let _serial = support::serially(&folders.home.join("state"), None);
    folders.report("panic", 2 * HOUR, &panic_fields(STD_MESSAGES[0]));
    let notice = folders.notice();
    folders.report("hang", Duration::ZERO, "duration_ms = 900\n");
    folders.report_named("hang", HOUR, HOUR, "duration_ms = 900\n");
    let (window, vcx) = setup(cx);
    vcx.update(|_, cx| offer_crash_report(window, notice, cx));
    vcx.run_until_parked();
    draw_refreshed(vcx);
    assert_eq!(
        toasts(vcx),
        ["Tenmoku quit unexpectedly"],
        "the earlier one only"
    );
    click(DISMISS, vcx);
    let names = folders.names();
    assert_eq!(
        (names.iter())
            .filter(|name| name.ends_with("-hang.toml"))
            .count(),
        2,
        "the later two neither offered nor marked seen: {names:?}"
    );
}

/// `time` as a report writes it: `2026-12-04T10:15:02.123Z`.
fn rfc3339(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap();
    let secs = since.as_secs();
    let (days, of_day) = ((secs / 86_400) as i64, secs % 86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60,
        since.subsec_millis()
    )
}
