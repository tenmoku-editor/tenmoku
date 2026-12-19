//! [`log_keymap_report`]: the keymap report worked out on the background
//! executor and logged once it's done, the newest keymap's alone.

use std::sync::Mutex;
use std::thread::{self, ThreadId};

use gpui::TestAppContext;

use super::*;

/// Records the `keymap: ` lines logged, with the thread that logged them:
/// tests run on threads of their own, and each reads its own lines.
struct Recorder(Mutex<Vec<(ThreadId, String)>>);

impl log::Log for Recorder {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let line = record.args().to_string();
        if record.level() == log::Level::Info && line.starts_with("keymap: ") {
            let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            lines.push((thread::current().id(), line));
        }
    }

    fn flush(&self) {}
}

static RECORDER: Recorder = Recorder(Mutex::new(Vec::new()));

/// The lines this thread has logged.
fn logged() -> Vec<String> {
    let lines = RECORDER.0.lock().unwrap_or_else(PoisonError::into_inner);
    let here = thread::current().id();
    (lines.iter())
        .filter(|(thread, _)| *thread == here)
        .map(|(_, line)| line.clone())
        .collect()
}

fn record() {
    // Set once for the binary: the other test may have set it.
    let _ = log::set_logger(&RECORDER);
    log::set_max_level(log::LevelFilter::Info);
}

/// `ctrl-k` bound twice, the editor's binding shadowing the one bound
/// everywhere, and `ctrl-x` delaying `ctrl-x ctrl-s`.
const SHADOWED_AND_DELAYED: &str = r#"
[[bindings]]
keys = "ctrl-k"
command = "editor.cut"

[[bindings]]
keys = "ctrl-k"
command = "editor.copy"
context = "editor"

[[bindings]]
keys = "ctrl-x"
command = "editor.paste"
context = "editor"

[[bindings]]
keys = "ctrl-x ctrl-s"
command = "editor.undo"
context = "editor"
"#;

/// `ctrl-j` delaying `ctrl-j ctrl-j`.
const DELAYED: &str = r#"
[[bindings]]
keys = "ctrl-j"
command = "editor.paste"
context = "editor"

[[bindings]]
keys = "ctrl-j ctrl-j"
command = "editor.undo"
context = "editor"
"#;

fn keymap(source: &str) -> fe_keymap::Keymap {
    let (keymap, diagnostics) = fe_keymap::load_keymap(source, None);
    assert_eq!(diagnostics, []);
    keymap
}

/// What [`fe_gpui::keymap_report`] finds in the keymap in use, as
/// [`log_keymap_report`] logs it.
fn report(cx: &mut TestAppContext) -> Vec<String> {
    let issues = cx.update(|cx| fe_gpui::keymap_report(cx));
    (issues.iter())
        .map(|issue| format!("keymap: {issue}"))
        .collect()
}

#[gpui::test]
fn the_keymap_report_is_logged_after_the_background_run(cx: &mut TestAppContext) {
    record();
    cx.update(|cx| fe_gpui::init_with_keymap(cx, keymap(SHADOWED_AND_DELAYED)));
    let expected = report(cx);
    let kinds = cx.update(|cx| fe_gpui::keymap_report(cx));
    assert!(
        (kinds.iter()).any(|issue| matches!(issue, fe_keymap::KeymapIssue::Shadowed { .. }))
            && (kinds.iter())
                .any(|issue| matches!(issue, fe_keymap::KeymapIssue::PrefixDelay { .. })),
        "{kinds:?}"
    );

    cx.update(log_keymap_report);
    assert_eq!(
        logged(),
        Vec::<String>::new(),
        "logged before the report ran"
    );
    cx.run_until_parked();
    assert_eq!(logged(), expected);
}

#[gpui::test]
fn a_reload_mid_report_logs_only_the_newer_keymap(cx: &mut TestAppContext) {
    record();
    cx.update(|cx| fe_gpui::init_with_keymap(cx, keymap(SHADOWED_AND_DELAYED)));
    let older = report(cx);
    cx.update(log_keymap_report);

    cx.update(|cx| fe_gpui::set_user_keymap(cx, keymap(DELAYED)));
    let newer = report(cx);
    assert_ne!(newer, older);
    cx.update(log_keymap_report);
    cx.run_until_parked();
    assert_eq!(logged(), newer);
}
