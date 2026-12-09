//! [`EditorView::paste_text`]: text given by the host pasted as Cmd-V or as
//! plain text, and with vim in normal mode put as `p` does.

use std::{cell::RefCell, rc::Rc};

use fe_buffer::{Buffer, ResolvedSelection};
use fe_editor::EditorModel;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{EditorInputEvent, PasteMode};
use crate::{EditorTheme, EditorView, init, set_vim_enabled, vim_registers};

type Heard = Rc<RefCell<Vec<EditorInputEvent>>>;

fn editor<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    caret: usize,
    vim: bool,
) -> (Entity<EditorView>, &'a mut VisualTestContext, Heard) {
    cx.update(init);
    let text = text.to_owned();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut model = EditorModel::new(Buffer::new(&text), None);
        model.set_cursor(caret);
        EditorView::new(model, EditorTheme::default_dark(cx), cx)
    });
    cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
    cx.update(|_, cx| set_vim_enabled(cx, vim));
    let heard = Heard::default();
    let sink = heard.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, event: &EditorInputEvent, _| {
            sink.borrow_mut().push(event.clone())
        })
        .detach()
    });
    cx.run_until_parked();
    (view, cx, heard)
}

fn text(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| view.model().text().to_string())
}

fn paste(
    view: &Entity<EditorView>,
    text: &str,
    linewise: bool,
    mode: PasteMode,
    cx: &mut VisualTestContext,
) -> bool {
    let pasted = view.update(cx, |view, cx| view.paste_text(text, linewise, mode, cx));
    cx.run_until_parked();
    pasted
}

fn undo(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    view.update(cx, |view, _| {
        view.model_mut().undo().unwrap();
    });
}

#[gpui::test]
fn as_paste_gives_each_caret_a_line_in_one_undo_step(cx: &mut TestAppContext) {
    let (view, cx, heard) = editor(cx, "\n\n", 0, false);
    // One caret on each of the three rows.
    view.update(cx, |view, _| {
        view.model_mut()
            .set_selections([0, 1, 2].map(|at| ResolvedSelection {
                range: at..at,
                reversed: false,
            }))
    });
    assert!(paste(&view, "a\nb\nc", false, PasteMode::AsPaste, cx));
    assert_eq!(text(&view, cx), "a\nb\nc");
    assert_eq!(heard.take().len(), 1);
    undo(&view, cx);
    assert_eq!(text(&view, cx), "\n\n");
}

#[gpui::test]
fn plain_puts_the_whole_text_at_each_caret_without_an_event(cx: &mut TestAppContext) {
    let (view, cx, heard) = editor(cx, "\n\n", 0, false);
    view.update(cx, |view, _| {
        view.model_mut()
            .set_selections([0, 1, 2].map(|at| ResolvedSelection {
                range: at..at,
                reversed: false,
            }))
    });
    assert!(paste(&view, "a\r\nb\nc", true, PasteMode::Plain, cx));
    assert_eq!(text(&view, cx), "a\nb\nc\na\nb\nc\na\nb\nc");
    assert_eq!(heard.take(), []);
    undo(&view, cx);
    assert_eq!(text(&view, cx), "\n\n");
}

#[gpui::test]
fn as_paste_tells_the_host_what_landed(cx: &mut TestAppContext) {
    let (view, cx, heard) = editor(cx, "ab", 1, false);
    assert!(paste(&view, "xy", false, PasteMode::AsPaste, cx));
    assert_eq!(text(&view, cx), "axyb");
    let version = view.read_with(cx, |view, _| view.model().buffer().version());
    assert_eq!(
        heard.take(),
        [EditorInputEvent::Pasted {
            range: 1..3,
            rows: 1,
            version
        }]
    );
}

#[gpui::test]
fn a_read_only_editor_refuses(cx: &mut TestAppContext) {
    let (view, cx, heard) = editor(cx, "ab", 1, false);
    view.update(cx, |view, cx| view.set_read_only(true, cx));
    for mode in [PasteMode::AsPaste, PasteMode::Plain] {
        assert!(!paste(&view, "xy", false, mode, cx));
    }
    assert_eq!(text(&view, cx), "ab");
    assert_eq!(heard.take(), []);
}

#[gpui::test]
fn vim_normal_as_paste_puts_linewise_text_below_and_p_repeats_it(cx: &mut TestAppContext) {
    let (view, cx, heard) = editor(cx, "one\ntwo", 1, true);
    assert!(paste(&view, "x\n", true, PasteMode::AsPaste, cx));
    assert_eq!(text(&view, cx), "one\nx\ntwo");
    assert_eq!(heard.take().len(), 1);
    cx.simulate_keystrokes("p");
    assert_eq!(text(&view, cx), "one\nx\nx\ntwo");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&view, cx), "one\nx\ntwo");
    assert_eq!(
        view.read_with(cx, |view, _| view.vim_mode()),
        Some("normal")
    );
}

#[gpui::test]
fn vim_normal_plain_inserts_at_the_caret_and_leaves_registers(cx: &mut TestAppContext) {
    let (view, cx, heard) = editor(cx, "abc", 1, true);
    cx.simulate_keystrokes("y l");
    let before = cx.update(|_, cx| vim_registers(cx).unwrap().get('"').cloned());
    assert!(before.is_some());
    assert!(paste(&view, "XY", false, PasteMode::Plain, cx));
    assert_eq!(text(&view, cx), "aXYbc");
    assert_eq!(
        view.read_with(cx, |view, _| view.vim_mode()),
        Some("normal")
    );
    let after = cx.update(|_, cx| vim_registers(cx).unwrap().get('"').cloned());
    assert_eq!(after, before);
    assert_eq!(heard.take(), []);
}

#[gpui::test]
fn vim_insert_as_paste_stays_in_insert_mode(cx: &mut TestAppContext) {
    let (view, cx, _) = editor(cx, "abc", 1, true);
    cx.simulate_keystrokes("i");
    assert!(paste(&view, "XY", false, PasteMode::AsPaste, cx));
    assert_eq!(text(&view, cx), "aXYbc");
    assert_eq!(
        view.read_with(cx, |view, _| view.vim_mode()),
        Some("insert")
    );
}
