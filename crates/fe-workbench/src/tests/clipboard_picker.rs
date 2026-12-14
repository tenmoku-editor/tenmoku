//! Paste from History (T2452): the picker lists what was copied, cut or
//! yanked, newest first; Enter pastes the selected entry into the editor it
//! was opened from (as Cmd-V, or vim's `p`), Shift-Enter as plain text,
//! Alt-P pins and Secondary-Backspace removes; opened from the terminal it
//! puts the entry on the clipboard. Clear History asks about pins, and with
//! `clipboard.history = false` the picker is empty and says it's off.

use std::{fs, sync::Arc, time::Duration};

use fe_buffer::{Buffer, ResolvedSelection};
use fe_config::{Settings, SettingsEvent};
use fe_gpui::EditorView;
use fe_lsp::fake::{InitializeReply, Reply, Script, Scripted, initialize_result};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::ui::clipboard::{self, Limits, Origin, OriginKind};
use lsp_types::{OneOf, PositionEncodingKind, ServerCapabilities};
use serde_json::{Value, json};

use super::{draw, lsp::Lsp, open, run_command, settings_file, sql_run::select};
use crate::{
    Launch, Workbench, clipboard_picker::ClipboardPicker, picker::Picker,
    terminal_panel::terminal_tabs_tests::until,
};

/// A workbench on a project with `a.txt` as `text`, its editor focused.
fn opened<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workbench>,
    Entity<EditorView>,
    &'a mut VisualTestContext,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, text).unwrap();
    let launch = Launch {
        root: Some(dir.path().to_owned()),
        file: Some((path, Some(Buffer::new(text).into()))),
    };
    let (workbench, cx, _) = open(cx, launch);
    let editor = (workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned()))
        .expect("a.txt shows");
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    draw(cx);
    (workbench, editor, cx, dir)
}

fn keys(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    draw(cx);
}

/// Records `text` as copied, as a widget writing the clipboard does.
fn copied(text: &str, cx: &mut VisualTestContext) {
    cx.update(|_, cx| clipboard::write_text(cx, text.into(), Origin::new(OriginKind::Copy)));
}

/// The history's texts, pinned first, then newest first.
fn texts(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let history = clipboard::history(cx).expect("installed");
        let history = history.borrow();
        history.entries().map(|e| e.text.to_string()).collect()
    })
}

/// Opens the picker with its key, and returns it.
fn open_picker(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Entity<Picker<ClipboardPicker>> {
    keys("secondary-alt-v", cx);
    shown_picker(workbench, cx).expect("the picker shows")
}

fn shown_picker(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Option<Entity<Picker<ClipboardPicker>>> {
    workbench.read_with(cx, |workbench, cx| workbench.clipboard_picker(cx))
}

/// The rows' first lines, in order.
fn firsts(picker: &Entity<Picker<ClipboardPicker>>, cx: &mut VisualTestContext) -> Vec<String> {
    let shown = picker.read_with(cx, |picker, _| picker.delegate.shown());
    shown.into_iter().map(|(first, _)| first).collect()
}

fn selected(picker: &Entity<Picker<ClipboardPicker>>, cx: &mut VisualTestContext) -> String {
    picker.read_with(cx, |picker, _| {
        picker.delegate.shown()[picker.selected()].0.clone()
    })
}

fn status(picker: &Entity<Picker<ClipboardPicker>>, cx: &mut VisualTestContext) -> Option<String> {
    use crate::PickerDelegate as _;
    picker.read_with(cx, |picker, _| {
        picker.delegate.status().map(|status| status.to_string())
    })
}

fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |view, _| view.model().text().to_string())
}

fn focused(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| editor.focus_handle(cx).contains_focused(window, cx))
}

#[gpui::test]
fn copies_cuts_and_yanks_are_listed_and_enter_pastes_at_the_carets(cx: &mut TestAppContext) {
    let (workbench, editor, cx, _dir) = opened("one\ntwo\nthree\n", cx);
    select(&editor, 0..3, cx);
    keys("secondary-c", cx);
    select(&editor, 4..7, cx);
    keys("secondary-x", cx);
    assert_eq!(text(&editor, cx), "one\n\nthree\n");
    cx.update(|_, cx| fe_gpui::set_vim_enabled(cx, true));
    select(&editor, 5..5, cx);
    keys("y y", cx);
    cx.update(|_, cx| fe_gpui::set_vim_enabled(cx, false));
    draw(cx);

    select(&editor, 0..0, cx);
    let picker = open_picker(&workbench, cx);
    let shown = picker.read_with(cx, |picker, _| picker.delegate.shown());
    let row = |first: &str, origin: &str| (first.to_owned(), origin.to_owned());
    assert_eq!(
        shown,
        [
            row("three", "Yank \"0"),
            row("two", "Cut"),
            row("one", "Copy")
        ]
    );
    let detail = |ix| picker.read_with(cx, |picker, _| picker.delegate.row_text(ix).1);
    assert_eq!(detail(0), "Yank \"0 · 1 line · just now");
    assert_eq!(detail(1), "Cut · 3 characters · just now");

    // The query matches the entries' text.
    cx.simulate_input("tw");
    draw(cx);
    assert_eq!(firsts(&picker, cx), ["two"]);

    keys("enter", cx);
    assert_eq!(text(&editor, cx), "twoone\n\nthree\n");
    assert!(shown_picker(&workbench, cx).is_none());
    assert!(focused(&editor, cx), "the editor has focus again");

    // A three-line entry at three carets: a line each.
    copied("x\ny\nz", cx);
    editor.update(cx, |view, _| {
        let carets = [0..0, 7..7, 8..8].map(|range| ResolvedSelection {
            range,
            reversed: false,
        });
        view.model_mut().set_selections(carets);
    });
    draw(cx);
    let picker = open_picker(&workbench, cx);
    assert_eq!(selected(&picker, cx), "x");
    keys("enter", cx);
    assert_eq!(text(&editor, cx), "xtwoone\ny\nzthree\n");
}

const RANGE: &str = "textDocument/rangeFormatting";

/// A Rust server that formats ranges: each pasted row indented by four.
fn formatting_server() -> Script {
    let mut init = initialize_result(Some(PositionEncodingKind::UTF8));
    init.capabilities = ServerCapabilities {
        document_range_formatting_provider: Some(OneOf::Left(true)),
        ..init.capabilities
    };
    Script {
        initialize: InitializeReply::Result(Box::new(init)),
        ..Script::default()
    }
}

/// Inserts four spaces at the start of each of `rows`, as the server
/// answers.
fn indent(rows: [u32; 2]) -> Scripted {
    let edit = |row: u32| {
        json!({
            "range": {
                "start": { "line": row, "character": 0 },
                "end": { "line": row, "character": 0 },
            },
            "newText": "    ",
        })
    };
    Scripted {
        reply: Reply::Result(Value::Array(rows.map(edit).to_vec())),
        delay: Duration::ZERO,
    }
}

#[gpui::test]
fn shift_enter_pastes_without_format_on_paste(cx: &mut TestAppContext) {
    let mut s = Lsp::with_scripts(cx, formatting_server(), Script::default());
    s.set_trust(true);
    let before = "fn main() {\n}\n";
    fs::write(s.path("src/main.rs"), before).unwrap();
    s.open("src/main.rs");
    let uri = s.uri("src/main.rs");
    s.fake
        .wait_for_document(&uri, "didOpen", |r| r.is_some_and(|r| r.open));
    let editor = (s.workbench)
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .unwrap();
    s.cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    let mut settings = Settings::default();
    settings.editor.format_on_paste = true;
    let event = SettingsEvent {
        settings: Arc::new(settings),
        previous: Arc::new(Settings::default()),
        diagnostics: Vec::new(),
    };
    (s.workbench).update(&mut s.cx, |w, cx| w.reload_settings(&event, cx));
    copied("a();\nb();\n", &mut s.cx);
    s.fake.set_reply(RANGE, indent([1, 2]));
    let at = "fn main() {\n".len();
    let ranges = |s: &Lsp| {
        (s.fake.records().iter())
            .filter(
                |r| matches!(r, fe_lsp::fake::Record::Request { method, .. } if method == RANGE),
            )
            .count()
    };

    // Enter pastes as Cmd-V does: formatted.
    select(&editor, at..at, &mut s.cx);
    open_picker(&s.workbench, &mut s.cx);
    keys("enter", &mut s.cx);
    let formatted = "fn main() {\n    a();\n    b();\n}\n";
    s.until("the paste formatted", |s| {
        editor.read_with(&s.cx, |view, _| {
            view.model().text().to_string() == formatted
        })
    });
    assert_eq!(ranges(&s), 1);

    // Shift-Enter pastes the text as it is.
    s.cx.update(|_, cx| editor.update(cx, |view, _| view.model_mut().set_cursor(at)));
    open_picker(&s.workbench, &mut s.cx);
    keys("shift-enter", &mut s.cx);
    s.draw();
    assert_eq!(
        text(&editor, &mut s.cx),
        "fn main() {\na();\nb();\n    a();\n    b();\n}\n"
    );
    assert_eq!(ranges(&s), 1, "no format asked");
    assert!(shown_picker(&s.workbench, &mut s.cx).is_none());
    assert!(focused(&editor, &mut s.cx));
}

#[gpui::test]
fn alt_p_pins_and_secondary_backspace_removes(cx: &mut TestAppContext) {
    let (workbench, _editor, cx, _dir) = opened("", cx);
    cx.update(|_, cx| {
        let limits = Limits {
            max_entries: 2,
            ..Limits::default()
        };
        clipboard::update(cx, |history| history.set_limits(limits));
    });
    for text in ["a", "b"] {
        copied(text, cx);
    }
    let picker = open_picker(&workbench, cx);
    assert_eq!(firsts(&picker, cx), ["b", "a"]);
    keys("down", cx);
    keys("alt-p", cx);
    // Pinned: on top, still selected.
    assert_eq!(firsts(&picker, cx), ["a", "b"]);
    assert_eq!(selected(&picker, cx), "a");
    // It outlasts the unpinned entries evicted past the limit.
    for text in ["c", "d", "e"] {
        copied(text, cx);
    }
    draw(cx);
    assert_eq!(texts(cx), ["a", "e", "d"]);
    assert_eq!(firsts(&picker, cx), ["a", "e", "d"]);
    assert_eq!(selected(&picker, cx), "a");

    // Secondary-Backspace removes the selected entry; the next is selected.
    keys("secondary-backspace", cx);
    assert_eq!(firsts(&picker, cx), ["e", "d"]);
    assert_eq!(texts(cx), ["e", "d"]);
    assert_eq!(selected(&picker, cx), "e");
    let query = picker.read_with(cx, |picker, cx| picker.input().read(cx).text().to_string());
    assert_eq!(query, "", "the query is left alone");

    // Alt-P on a pinned entry unpins it.
    let pinned = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let history = clipboard::history(cx).unwrap();
            let pinned: Vec<String> = (history.borrow().entries())
                .filter(|e| e.pinned)
                .map(|e| e.text.to_string())
                .collect();
            pinned
        })
    };
    keys("alt-p", cx);
    assert_eq!(pinned(cx), ["e"]);
    keys("alt-p", cx);
    assert_eq!(pinned(cx), Vec::<String>::new());
    assert_eq!(selected(&picker, cx), "e");
}

#[gpui::test]
fn in_vim_normal_mode_enter_puts_a_linewise_entry_below_and_p_repeats_it(cx: &mut TestAppContext) {
    let (workbench, editor, cx, _dir) = opened("x\ny\n", cx);
    cx.update(|_, cx| fe_gpui::set_vim_enabled(cx, true));
    draw(cx);
    let yank = Origin {
        linewise: true,
        register: Some('a'),
        ..Origin::new(OriginKind::Yank)
    };
    cx.update(|_, cx| clipboard::write_text(cx, "line\n".into(), yank));
    select(&editor, 0..0, cx);
    let picker = open_picker(&workbench, cx);
    assert_eq!(
        picker.read_with(cx, |picker, _| picker.delegate.shown()),
        [("line".to_owned(), "Yank \"a".to_owned())]
    );
    keys("enter", cx);
    assert_eq!(text(&editor, cx), "x\nline\ny\n");
    assert!(focused(&editor, cx));
    keys("p", cx);
    assert_eq!(text(&editor, cx), "x\nline\nline\ny\n");
}

#[gpui::test]
fn from_the_terminal_enter_puts_the_entry_on_the_clipboard(cx: &mut TestAppContext) {
    // The pty's threads wake the terminal's event task.
    cx.executor().allow_parking();
    let (workbench, editor, cx, _dir) = opened("", cx);
    let terminal = workbench.read_with(cx, |workbench, _| workbench.terminal().clone());
    terminal.update(cx, |terminal, _| terminal.set_shell("/bin/sh", &[]));
    copied("first", cx);
    copied("second", cx);
    run_command("terminal.toggle", cx);
    until(cx, "the terminal focused", |cx| {
        cx.update(|window, cx| terminal.focus_handle(cx).contains_focused(window, cx))
    });

    run_command("clipboard.show_history", cx);
    assert!(shown_picker(&workbench, cx).is_some());
    keys("down", cx);
    keys("enter", cx);
    let written = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(written.as_deref(), Some("first"));
    assert_eq!(texts(cx), ["first", "second"], "moved to the top");
    assert_eq!(text(&editor, cx), "", "nothing pasted");
    let items = workbench.read_with(cx, |workbench, cx| {
        workbench.status_bar().read(cx).items(cx)
    });
    assert!(
        items
            .iter()
            .any(|item| item.text.as_ref() == "Copied to the clipboard"),
        "{items:?}"
    );
    assert!(cx.update(|window, cx| terminal.focus_handle(cx).contains_focused(window, cx)));
}

#[gpui::test]
fn clear_history_with_a_pin_asks_and_keep_pinned_keeps_it(cx: &mut TestAppContext) {
    let (_workbench, _editor, cx, _dir) = opened("", cx);
    for text in ["a", "b", "c"] {
        copied(text, cx);
    }
    cx.update(|_, cx| {
        let history = clipboard::history(cx).unwrap();
        let id = history.borrow().entries().last().unwrap().id;
        clipboard::update(cx, |history| history.set_pinned(id, true));
    });
    run_command("clipboard.clear_history", cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Keep Pinned");
    draw(cx);
    assert_eq!(texts(cx), ["a"]);

    // With no pins left to lose it clears without asking.
    cx.update(|_, cx| {
        let history = clipboard::history(cx).unwrap();
        let id = history.borrow().entries().next().unwrap().id;
        clipboard::update(cx, |history| history.set_pinned(id, false));
    });
    run_command("clipboard.clear_history", cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(texts(cx), Vec::<String>::new());
}

#[gpui::test]
fn with_history_off_the_picker_says_so_and_lists_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    settings_file(dir.path(), "[clipboard]\nhistory = false\n", cx);
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = open(cx, launch);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    copied("one", cx);
    run_command("clipboard.show_history", cx);
    let picker = shown_picker(&workbench, cx).expect("the picker shows");
    assert_eq!(firsts(&picker, cx), Vec::<String>::new());
    assert_eq!(
        status(&picker, cx).as_deref(),
        Some("Clipboard history is off")
    );
}

#[gpui::test]
fn an_empty_history_says_nothing_was_copied(cx: &mut TestAppContext) {
    let (workbench, _editor, cx, _dir) = opened("", cx);
    let picker = open_picker(&workbench, cx);
    assert_eq!(status(&picker, cx).as_deref(), Some("Nothing copied yet"));
    copied("one", cx);
    draw(cx);
    assert_eq!(firsts(&picker, cx), ["one"]);
    assert_eq!(status(&picker, cx), None);
}
