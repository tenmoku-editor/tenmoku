//! The editor's copies and cuts, and every vim yank and delete, are
//! recorded in the app's clipboard history ([`fe_ui::clipboard`]) with
//! where they came from: the command, or the register written.

use fe_buffer::{Buffer, ResolvedSelection};
use fe_editor::EditorModel;
use fe_ui::clipboard::{self, ClipboardLog, Limits, Origin, OriginKind};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::{EditorTheme, EditorView, init, set_vim_enabled};

/// A focused editor showing `text`, selecting `selected`, with the history
/// installed if `log`.
fn editor<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    selected: std::ops::Range<usize>,
    log: bool,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    cx.update(init);
    if log {
        cx.update(|cx| ClipboardLog::install(cx, Limits::default()));
    }
    let text = text.to_owned();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut model = EditorModel::new(Buffer::new(&text), None);
        model.set_selections([ResolvedSelection {
            range: selected,
            reversed: false,
        }]);
        EditorView::new(model, EditorTheme::default_dark(cx), cx)
    });
    cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
    cx.run_until_parked();
    (view, cx)
}

fn vim_on(cx: &mut VisualTestContext) {
    cx.update(|_, cx| set_vim_enabled(cx, true));
    cx.run_until_parked();
}

/// The history's entries, newest first: text and origin.
fn entries(cx: &mut VisualTestContext) -> Vec<(String, Origin)> {
    cx.update(|_, cx| {
        let history = clipboard::history(cx).expect("installed");
        let history = history.borrow();
        (history.entries())
            .map(|entry| (entry.text.to_string(), entry.origin))
            .collect()
    })
}

fn origin(kind: OriginKind, register: Option<char>, linewise: bool) -> Origin {
    Origin {
        register,
        linewise,
        ..Origin::new(kind)
    }
}

fn clipboard_text(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn text(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| view.model().text().to_string())
}

#[gpui::test]
fn copy_and_cut_record_copy_and_cut(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, "one two\nthree", 0..3, true);
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(clipboard_text(cx).as_deref(), Some("one"));
    assert_eq!(
        entries(cx),
        [("one".to_owned(), origin(OriginKind::Copy, None, false))]
    );

    // With only a caret, the caret's row, whole.
    view.update(cx, |view, _| view.model_mut().set_cursor(9));
    cx.simulate_keystrokes("cmd-x");
    assert_eq!(text(&view, cx), "one two\n");
    assert_eq!(clipboard_text(cx).as_deref(), Some("three\n"));
    assert_eq!(
        entries(cx),
        [
            ("three\n".to_owned(), origin(OriginKind::Cut, None, true)),
            ("one".to_owned(), origin(OriginKind::Copy, None, false)),
        ]
    );

    // A selection ending in a line break is still charwise.
    view.update(cx, |view, _| {
        view.model_mut().set_selections([ResolvedSelection {
            range: 4..8,
            reversed: false,
        }])
    });
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(
        entries(cx)[0],
        ("two\n".to_owned(), origin(OriginKind::Copy, None, false))
    );
}

#[gpui::test]
fn vim_yanks_and_deletes_record_their_registers(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, "alpha beta\ngamma\ndelta", 0..0, true);
    vim_on(cx);
    cx.simulate_keystrokes("y i w");
    assert_eq!(
        entries(cx),
        [(
            "alpha".to_owned(),
            origin(OriginKind::Yank, Some('0'), false)
        )]
    );
    cx.simulate_keystrokes("j \" b d d");
    assert_eq!(text(&view, cx), "alpha beta\ndelta");
    assert_eq!(
        entries(cx)[0],
        (
            "gamma\n".to_owned(),
            origin(OriginKind::Delete, Some('b'), true)
        )
    );
    // A small delete goes to `-`; `"_` records nothing.
    cx.simulate_keystrokes("x \" _ d d");
    let texts: Vec<_> = entries(cx)
        .into_iter()
        .map(|(text, o)| (text, o.register))
        .collect();
    assert_eq!(
        texts,
        [
            ("d".to_owned(), Some('-')),
            ("gamma\n".to_owned(), Some('b')),
            ("alpha".to_owned(), Some('0')),
        ]
    );
    assert_eq!(text(&view, cx), "alpha beta");
}

#[gpui::test]
fn a_clipboard_yank_records_one_entry(cx: &mut TestAppContext) {
    let (_view, cx) = editor(cx, "one\ntwo", 0..0, true);
    vim_on(cx);
    cx.simulate_keystrokes("\" + y y");
    assert_eq!(clipboard_text(cx).as_deref(), Some("one\n"));
    assert_eq!(
        entries(cx),
        [(
            "one\n".to_owned(),
            origin(OriginKind::Yank, Some('+'), true)
        )]
    );
}

#[gpui::test]
fn with_no_log_copy_still_writes_the_clipboard(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, "one two", 4..7, false);
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(clipboard_text(cx).as_deref(), Some("two"));
    cx.simulate_keystrokes("cmd-x");
    assert_eq!(text(&view, cx), "one ");
    vim_on(cx);
    cx.simulate_keystrokes("0 \" + y w");
    assert_eq!(clipboard_text(cx).as_deref(), Some("one "));
    cx.update(|_, cx| assert!(clipboard::history(cx).is_none()));
}
