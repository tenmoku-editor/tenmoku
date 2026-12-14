//! Ask the Codebase: a question ranks the project's code chunks, each row
//! with its place and a preview line; the status while the index builds and
//! with nothing typed; Enter opens at the chunk and back returns; previews
//! in the active editor only; `?` in quick open hands over; and no command
//! in a remote window.

use std::{
    fs,
    path::{Path, PathBuf},
};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::{EditorView, commands::RunCommand};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{open_root, remote_no_ai, slashed};
use crate::{Picker, PickerDelegate as _, Workbench, ask_picker::AskPicker, workbench::Palette};

const CLIENT_RS: &str = "\
//! The HTTP client.

use std::time::Duration;

/// Sends one message to the server.
pub fn send(body: &str) -> usize {
    body.len()
}

/// Retries failed requests with a growing backoff.
///
/// Gives up after `attempts`.
pub fn retry_request(attempts: u32) -> Duration {
    Duration::from_millis(100 * u64::from(attempts))
}
";

const GUIDE_MD: &str = "\
# Guide

## Sending

Messages go out one at a time.
";

const LAMPS_RS: &str = "\
/// Polishes the brass lanterns until they shine.
pub fn polish_lanterns() {}
";

/// A file whose lantern code is far down, past a long function.
fn far_rs() -> String {
    let filler: String = (0..150).map(|n| format!("    let x{n} = {n};\n")).collect();
    format!(
        "pub fn filler() {{\n{filler}}}\n\n/// Hangs the brass lanterns in the hall.\npub fn hang() {{}}\n"
    )
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// A workbench rooted at a temp dir holding `files`, its window active, and
/// the root as the index resolves it.
fn rooted<'a>(
    files: &[(&str, &str)],
    cx: &'a mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<Workbench>,
    &'a mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    for (name, text) in files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let (workbench, cx) = open_root(cx, &root);
    cx.update(|window, _| window.activate_window());
    draw(cx);
    (dir, root, workbench, cx)
}

/// Opens `path` in the active pane, focused: its editor.
fn open(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    cx.update(|window, cx| {
        let focus = pane.read(cx).focus_target(cx);
        window.focus(&focus, cx);
    });
    draw(cx);
    active_editor(workbench, cx)
}

fn active_editor(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<EditorView> {
    (workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned()))
        .expect("a file is shown")
}

/// Runs command `id` where focus is, in the workbench's context.
fn run(workbench: &Entity<Workbench>, id: &str, cx: &mut VisualTestContext) {
    // An action reaches the root's listeners only from focus within.
    cx.update(|window, cx| {
        if window.focused(cx).is_none() {
            window.focus(&workbench.focus_handle(cx), cx);
        }
    });
    let context = ContextStack::new().with(ContextFrame::new("workbench"));
    let run = RunCommand(Invocation::of(id).unwrap().context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

fn picker(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<Picker<AskPicker>> {
    (workbench.read_with(cx, |workbench, cx| workbench.ask_picker(cx))).expect("the picker shows")
}

/// Types `question` into the picker and waits for its answer and previews.
fn ask(workbench: &Entity<Workbench>, question: &str, cx: &mut VisualTestContext) {
    let picker = picker(workbench, cx);
    let input = picker.read_with(cx, |picker, _| picker.input().clone());
    input.update(cx, |input, cx| input.set_text(question, cx));
    // Setting the text doesn't say it changed.
    picker.update(cx, |picker, cx| {
        picker.delegate.update_matches(question.to_owned(), cx)
    });
    settle(&picker, cx);
}

/// Draws until the picker's query is answered.
fn settle(picker: &Entity<Picker<AskPicker>>, cx: &mut VisualTestContext) {
    for _ in 0..200 {
        draw(cx);
        if !picker.read_with(cx, |picker, _| picker.delegate.busy()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    draw(cx);
}

/// Each row's accessible label, its path written with `/`.
fn labels(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    let picker = picker(workbench, cx);
    let labels = picker.read_with(cx, |picker, cx| picker.delegate.labels(cx));
    labels.into_iter().map(slashed).collect()
}

fn status(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    let picker = picker(workbench, cx);
    picker.read_with(cx, |picker, _| picker.delegate.status_text())
}

/// The active editor's file and caret, as a row and column.
fn landed(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (PathBuf, (u32, u32)) {
    let editor = active_editor(workbench, cx);
    editor.read_with(cx, |view, _| {
        let model = view.model();
        let point = model
            .text()
            .offset_to_point(model.primary_selection().head());
        let path = model.path().expect("a file").to_owned();
        (path, (point.row, point.column))
    })
}

#[gpui::test]
fn a_question_lists_ranked_chunks_with_previews(cx: &mut TestAppContext) {
    let files = [("src/client.rs", CLIENT_RS), ("docs/guide.md", GUIDE_MD)];
    let (_dir, _root, workbench, cx) = rooted(&files, cx);
    run(&workbench, "search.ask_codebase", cx);
    assert_eq!(
        workbench.read_with(cx, |workbench, _| workbench.palette),
        Some(Palette::Ask)
    );
    ask(&workbench, "where do we retry requests", cx);
    let found = labels(&workbench, cx);
    assert_eq!(
        found.first().map(String::as_str),
        Some("retry_request, src/client.rs:10, Retries failed requests with a growing backoff."),
        "{found:?}"
    );
    assert_eq!(status(&workbench, cx), "");

    // A section's preview is the line under its heading; a header's name is
    // its file's.
    ask(&workbench, "messages go out one at a time", cx);
    let found = labels(&workbench, cx);
    assert!(
        found.contains(&"Sending, docs/guide.md:3, Guide, Messages go out one at a time.".into()),
        "{found:?}"
    );
    ask(&workbench, "http client duration", cx);
    let found = labels(&workbench, cx);
    assert!(
        found.contains(&"client.rs, src/client.rs:1, The HTTP client.".into()),
        "{found:?}"
    );

    ask(&workbench, "zebra giraffe", cx);
    assert_eq!(labels(&workbench, cx), Vec::<String>::new());
    assert_eq!(status(&workbench, cx), "No code matches the question");
}

#[gpui::test]
fn status_while_indexing_and_empty(cx: &mut TestAppContext) {
    let (_dir, _root, workbench, cx) = rooted(&[("src/client.rs", CLIENT_RS)], cx);
    let (gate, wait) = async_channel::bounded::<()>(1);
    workbench.update(cx, |workbench, _| {
        workbench.code_search.live.build_gate = Some(wait)
    });
    run(&workbench, "search.ask_codebase", cx);
    let hint = "Ask a question or type some words, such as: where do we retry requests";
    assert_eq!(status(&workbench, cx), hint);

    ask(&workbench, "retry", cx);
    assert_eq!(status(&workbench, cx), "Indexing… 0 files");
    assert_eq!(labels(&workbench, cx), Vec::<String>::new());

    // Once built, the question is asked again.
    drop(gate);
    let picker = picker(&workbench, cx);
    settle(&picker, cx);
    assert_eq!(status(&workbench, cx), "");
    let found = labels(&workbench, cx);
    assert!(found[0].starts_with("retry_request, "), "{found:?}");

    ask(&workbench, "", cx);
    assert_eq!(status(&workbench, cx), hint);
    assert_eq!(labels(&workbench, cx), Vec::<String>::new());
}

#[gpui::test]
fn enter_opens_at_the_chunk_and_back_returns(cx: &mut TestAppContext) {
    let files = [
        ("src/client.rs", CLIENT_RS),
        ("notes.txt", "one\ntwo\nthree\n"),
    ];
    let (_dir, root, workbench, cx) = rooted(&files, cx);
    let notes = root.join("notes.txt");
    let editor = open(&workbench, &notes, cx);
    let before = landed(&workbench, cx);
    assert_eq!(before, (notes.clone(), (0, 0)));

    run(&workbench, "search.ask_codebase", cx);
    ask(&workbench, "where do we retry requests", cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        workbench.read_with(cx, |workbench, _| workbench.palette),
        None
    );
    // At the name, past its doc comment.
    let opened = active_editor(&workbench, cx);
    assert_ne!(opened, editor);
    assert_eq!(
        landed(&workbench, cx),
        (root.join("src/client.rs"), (12, 7))
    );
    assert!(cx.update(|window, cx| opened.focus_handle(cx).is_focused(window)));

    run(&workbench, "nav.back", cx);
    assert_eq!(landed(&workbench, cx), before);
}

#[gpui::test]
fn selection_previews_in_the_active_editor_only(cx: &mut TestAppContext) {
    let far = far_rs();
    let files = [("src/lamps.rs", LAMPS_RS), ("src/far.rs", far.as_str())];
    let (_dir, root, workbench, cx) = rooted(&files, cx);
    cx.simulate_resize(gpui::size(gpui::px(800.), gpui::px(300.)));
    let editor = open(&workbench, &root.join("src/far.rs"), cx);
    let scroll = |cx: &mut VisualTestContext| editor.read_with(cx, |view, _| view.scroll_top());
    let tabs = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| workbench.pane().read(cx).tabs().len())
    };
    assert_eq!(scroll(cx), 0.);
    assert_eq!(tabs(cx), 1);

    run(&workbench, "search.ask_codebase", cx);
    ask(&workbench, "polish brass lanterns", cx);
    let found = labels(&workbench, cx);
    assert!(found[0].starts_with("polish_lanterns, "), "{found:?}");
    assert!(found[1].starts_with("hang, src/far.rs:"), "{found:?}");
    assert_eq!(
        scroll(cx),
        0.,
        "the first row, in another file, isn't previewed"
    );

    // Down to the row in the active editor's file: it scrolls there.
    cx.simulate_keystrokes("down");
    draw(cx);
    let hang = (far.lines().position(|line| line.contains("Hangs"))).unwrap() as u32;
    let shown = editor.read_with(cx, |view, _| view.shows_buffer_row(hang).expect("drawn"));
    assert!(shown, "scrolled to it");
    let scrolled = scroll(cx);
    assert!(scrolled > 0.);

    // Up to the row in another file: nothing opens, nothing moves.
    cx.simulate_keystrokes("up");
    draw(cx);
    assert_eq!(tabs(cx), 1);
    assert_eq!(active_editor(&workbench, cx), editor);
    assert_eq!(scroll(cx), scrolled);

    // Dismissing puts the scroll back.
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert_eq!(
        workbench.read_with(cx, |workbench, _| workbench.palette),
        None
    );
    assert_eq!(scroll(cx), 0.);
    assert_eq!(tabs(cx), 1);
}

#[gpui::test]
fn question_mark_in_quick_open_hands_over(cx: &mut TestAppContext) {
    let (_dir, _root, workbench, cx) = rooted(&[("src/client.rs", CLIENT_RS)], cx);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    cx.simulate_keystrokes("cmd-p");
    draw(cx);
    assert!(workbench.read_with(cx, |workbench, _| workbench.palette_open()));
    cx.simulate_input("?retry");
    draw(cx);
    assert!(!workbench.read_with(cx, |workbench, _| workbench.palette_open()));
    let picker = picker(&workbench, cx);
    settle(&picker, cx);
    let input = picker.read_with(cx, |picker, cx| picker.input().read(cx).text().to_owned());
    assert_eq!(input, "retry", "without the ?");
    assert_eq!(
        picker.read_with(cx, |picker, _| picker.delegate.query().to_owned()),
        "retry"
    );
    let found = labels(&workbench, cx);
    assert!(found[0].starts_with("retry_request, "), "{found:?}");
    cx.update(|window, cx| {
        assert!(picker.focus_handle(cx).is_focused(window), "typing goes on");
    });
}

#[gpui::test]
fn not_offered_in_a_remote_window(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = remote_no_ai::opened(cx, true);
    let ids = remote_no_ai::palette_ids(&workbench, cx);
    assert!(!ids.iter().any(|id| id == "search.ask_codebase"), "{ids:?}");
}

#[gpui::test]
fn offered_in_a_local_window(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = remote_no_ai::opened(cx, false);
    let ids = remote_no_ai::palette_ids(&workbench, cx);
    assert!(ids.iter().any(|id| id == "search.ask_codebase"), "{ids:?}");
}
