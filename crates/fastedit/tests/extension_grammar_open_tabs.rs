//! A tab open before its extension's grammar registers is plain text, and
//! is detected again once the grammar does: a restored tab is made at
//! launch, before the grammar has compiled.

#[allow(dead_code)]
#[path = "../src/config.rs"]
mod config;
#[allow(dead_code)]
#[path = "../src/theme.rs"]
mod theme;

#[path = "support/extension_tabs.rs"]
mod extension_tabs;

use std::{
    fs,
    time::{Duration, Instant},
};

use extension_tabs::{SERIAL, draw, install, load, open, registered, window};
use gpui::TestAppContext;

#[gpui::test]
fn a_tab_open_before_its_grammar_registers_highlights_once_it_does(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // The project's watcher thread wakes the event loop.
    cx.executor().allow_parking();
    let state = tempfile::tempdir().unwrap();
    let extensions = state.path().join("extensions");
    fs::create_dir_all(&extensions).unwrap();
    let project = tempfile::tempdir().unwrap();
    let file = project.path().join("a.jsonx_late");
    fs::write(&file, "\"a\"\n").unwrap();
    let sender = load(cx, state.path());
    let (workbench, mut cx) = window(cx, project.path());
    let (editor, language) = open(&workbench, &file, &mut cx);
    assert_eq!(language, None);

    install(
        &extensions,
        "late",
        "jsonx_late",
        "extensions = [\"jsonx_late\"]\nhighlights = \"highlights.scm\"",
    );
    fs::write(extensions.join("late/highlights.scm"), "(string) @string\n").unwrap();
    sender.send(vec![extensions]);
    registered(&mut cx, "jsonx_late");
    let deadline = Instant::now() + Duration::from_secs(30);
    let language = loop {
        draw(&mut cx);
        let language = editor.read_with(&cx, |editor, _| {
            editor.syntax().map(|syntax| syntax.language().name())
        });
        if language.is_some() || Instant::now() >= deadline {
            break language;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(language, Some("jsonx_late"));
}
