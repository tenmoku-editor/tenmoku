//! A tab detected as one language is detected again once a grammar that
//! claims its file registers, unless its language was chosen by hand.

#[allow(dead_code)]
#[path = "../src/config.rs"]
mod config;
#[allow(dead_code)]
#[path = "support/extension_tabs.rs"]
mod extension_tabs;
#[allow(dead_code)]
#[path = "../src/theme.rs"]
mod theme;

use std::{
    fs,
    time::{Duration, Instant},
};

use extension_tabs::{SERIAL, draw, install, load, open, registered, window};
use gpui::TestAppContext;

const KEYS: &str = "extensions = [\"retake.json\"]";

/// Opens `names` in a project, `hand` of them then set to `json` by hand;
/// installs the grammar and returns the language each
/// editor has once it registered and a few frames drew.
fn run(cx: &mut TestAppContext, names: &[&str], hand: Option<&str>) -> Vec<Option<&'static str>> {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let state = tempfile::tempdir().unwrap();
    let extensions = state.path().join("extensions");
    fs::create_dir_all(&extensions).unwrap();
    let project = tempfile::tempdir().unwrap();
    let sender = load(cx, state.path());
    let (workbench, mut cx) = window(cx, project.path());
    let mut editors = Vec::new();
    for name in names {
        let file = project.path().join(name);
        fs::write(&file, "\"a\"\n").unwrap();
        let (editor, language) = open(&workbench, &file, &mut cx);
        assert_eq!(language, Some("json"));
        if hand == Some(name) {
            editor.update(&mut cx, |editor, cx| editor.set_language(Some("json"), cx));
        }
        editors.push(editor);
    }
    install(&extensions, "retake", "jsonx_retake", KEYS);
    sender.send(vec![extensions]);
    registered(&mut cx, "jsonx_retake");
    let language = |cx: &mut gpui::VisualTestContext| {
        (editors.iter())
            .map(|editor| {
                editor.read_with(cx, |editor, _| {
                    editor.syntax().map(|syntax| syntax.language().name())
                })
            })
            .collect::<Vec<_>>()
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        draw(&mut cx);
        let found = language(&mut cx);
        if found.contains(&Some("jsonx_retake")) || Instant::now() >= deadline {
            for _ in 0..5 {
                draw(&mut cx);
            }
            return language(&mut cx);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn a_detected_tab_takes_a_grammar_that_registers_for_its_file(cx: &mut TestAppContext) {
    let found = run(cx, &["a.retake.json"], None);
    assert_eq!(found, [Some("jsonx_retake")]);
}

#[gpui::test]
fn a_tab_chosen_by_hand_keeps_its_language_when_a_grammar_registers(cx: &mut TestAppContext) {
    // The detected tab proves the re-detection ran; the chosen one is left.
    let found = run(
        cx,
        &["a.retake.json", "b.retake.json"],
        Some("b.retake.json"),
    );
    assert_eq!(found, [Some("jsonx_retake"), Some("json")]);
}

#[gpui::test]
fn a_tab_on_another_file_keeps_its_language(cx: &mut TestAppContext) {
    let found = run(cx, &["a.retake.json", "a.json"], None);
    assert_eq!(found, [Some("jsonx_retake"), Some("json")]);
}
