//! Tab expanding an Emmet abbreviation (`emmet.expand_or_tab`), through the
//! real keymap: in the languages `emmet.languages` lists, with `emmet.tab`
//! on, in vim's insert mode; everywhere else Tab does what `editor.tab`, a
//! snippet, the completion menu, ghost text or vim's normal mode have it do.

use std::sync::Arc;

use fe_buffer::{Origin, ResolvedSelection};
use fe_config::{Settings, SettingsEvent};
use fe_editor::ghost_text::GhostText;
use fe_gpui::{EditorView, set_vim_enabled};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use tempfile::TempDir;

use super::{
    completion_as_you_type::{DELAY, labels, open_at_end, shown, wait},
    draw,
    embedded_shading::{open, settle, workbench, write},
    lsp::Lsp,
    run_command_in, toasts,
};
use crate::Workbench;

pub(super) struct Opened {
    _dir: TempDir,
    pub(super) workbench: Entity<Workbench>,
    pub(super) editor: Entity<EditorView>,
}

/// `marked` opened as a file `name` and focused, a caret at each of its `|`s
/// (none of them: at its start).
pub(super) fn opened<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    marked: &str,
) -> (Opened, &'a mut VisualTestContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, false);
    let pieces: Vec<&str> = marked.split('|').collect();
    let editor = open(&workbench, &write(&dir, name, &pieces.concat()), cx);
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    let mut at = 0;
    let carets: Vec<usize> = (pieces[..pieces.len() - 1].iter())
        .map(|piece| {
            at += piece.len();
            at
        })
        .collect();
    if !carets.is_empty() {
        editor.update(cx, |view, cx| {
            select_carets(view, &carets);
            cx.notify();
        });
    }
    settle(cx);
    let opened = Opened {
        _dir: dir,
        workbench,
        editor,
    };
    (opened, cx)
}

/// The text with a `|` at each caret, and `[…]` round each selection.
pub(super) fn marked(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |view, _| {
        let model = view.model();
        let mut text = model.text().to_string();
        let mut selections = model.selections();
        selections.sort_by_key(|selection| selection.range.start);
        for selection in selections.into_iter().rev() {
            let range = selection.range;
            if range.is_empty() {
                text.insert(range.start, '|');
            } else {
                text.insert(range.end, ']');
                text.insert(range.start, '[');
            }
        }
        text
    })
}

/// The whole text replaced by `text`, as an edit.
fn replace(view: &mut EditorView, text: &str) {
    let len = view.model().text().len();
    view.model_mut().select_range(0..len, false);
    view.model_mut().insert(text);
}

/// A caret at each of `offsets`.
fn select_carets(view: &mut EditorView, offsets: &[usize]) {
    (view.model_mut()).set_selections(offsets.iter().map(|&at| ResolvedSelection {
        range: at..at,
        reversed: false,
    }));
}

pub(super) fn tab(cx: &mut VisualTestContext) {
    draw(cx);
    cx.simulate_keystrokes("tab");
    draw(cx);
}

/// Types `text` and presses Tab.
fn type_tab(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(text);
    tab(cx);
}

pub(super) fn reload(
    workbench: &Entity<Workbench>,
    change: impl FnOnce(&mut Settings),
    cx: &mut VisualTestContext,
) {
    let mut settings = Settings::default();
    change(&mut settings);
    let event = SettingsEvent {
        settings: Arc::new(settings),
        previous: Arc::new(Settings::default()),
        diagnostics: Vec::new(),
    };
    workbench.update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
    settle(cx);
}

/// Whether Tab only indented: `after` is `before` with blanks added.
#[track_caller]
fn assert_indented(before: &str, after: &str) {
    let blankless = |text: &str| text.replace([' ', '\t', '|', '[', ']'], "");
    assert_eq!(blankless(after), blankless(before), "{after:?}");
    assert!(after.len() > before.len(), "{after:?}");
}

#[gpui::test]
fn html_expands_then_tab_walks_the_stops_and_leaves(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<body>\n|\n</body>\n");
    type_tab("ul>li*2", cx);
    let expanded = marked(&s.editor, cx);
    assert!(expanded.contains("<li>|</li>"), "{expanded}");
    assert_eq!(expanded.matches("<li>").count(), 2, "{expanded}");

    tab(cx);
    let second = marked(&s.editor, cx);
    assert_eq!(second.replace('|', ""), expanded.replace('|', ""));
    assert!(second.find('|') > expanded.find('|'), "{second}");
    assert!(second.contains("<li>|</li>\n"), "{second}");

    tab(cx);
    let end = marked(&s.editor, cx);
    assert!(end.contains("</ul>|"), "{end}");
    assert!(!s.editor.read_with(cx, |view, _| view.model().in_snippet()));
}

#[gpui::test]
fn an_unknown_word_a_selection_and_two_carets_indent(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<p>\n|\n</p>\n");
    cx.simulate_input("hello");
    let before = marked(&s.editor, cx);
    tab(cx);
    assert_indented(&before, &marked(&s.editor, cx));
    assert_eq!(toasts(&s.workbench, cx), Vec::<String>::new());

    // A selection of an abbreviation that would expand.
    s.editor.update(cx, |view, _| {
        let text = view.model().text().to_string();
        replace(view, &text.replace(text.trim(), "<p>\ndiv\n</p>"));
        view.model_mut().select_range(4..7, false);
    });
    settle(cx);
    tab(cx);
    // As `editor.tab` has it: the indent in place of the selection.
    let after = marked(&s.editor, cx);
    assert_eq!(after.replace(' ', ""), "<p>\n|\n</p>\n", "{after:?}");

    s.editor.update(cx, |view, _| {
        replace(view, "<p>\ndiv\ndiv\n</p>\n");
        select_carets(view, &[7, 11]);
    });
    settle(cx);
    tab(cx);
    let after = marked(&s.editor, cx);
    assert_eq!(after.matches('|').count(), 2, "{after}");
    assert_indented("<p>\ndiv|\ndiv|\n</p>\n", &after);
}

#[gpui::test]
fn a_css_selector_indents_and_a_declaration_expands(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.css", "|\na {\n  \n}\n");
    cx.simulate_input("di");
    let before = marked(&s.editor, cx);
    tab(cx);
    assert_indented(&before, &marked(&s.editor, cx));

    s.editor.update(cx, |view, _| {
        replace(view, "a {\n  \n}\n");
        view.model_mut().select_range(6..6, false);
    });
    settle(cx);
    type_tab("df", cx);
    assert_eq!(marked(&s.editor, cx), "a {\n  display: flex;|\n}\n");
}

/// A value already written stays, however compactly.
#[gpui::test]
fn a_compact_value_is_not_expanded(cx: &mut TestAppContext) {
    for name in ["a.css", "a.scss", "a.less"] {
        for text in [
            "a { margin:10px|; }\n",
            "a { margin:10|px; }\n",
            "a { top:10px|; }\n",
            "a { color:red| }\n",
            "a { font-size:12px| }\n",
        ] {
            let (s, cx) = opened(cx, name, text);
            tab(cx);
            assert_indented(text, &marked(&s.editor, cx));
        }
    }
}

#[gpui::test]
fn with_tab_off_it_indents_and_the_command_still_expands(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<p>\n|\n</p>\n");
    reload(&s.workbench, |settings| settings.emmet.tab = false, cx);
    cx.simulate_input("ul>li");
    let before = marked(&s.editor, cx);
    tab(cx);
    let indented = marked(&s.editor, cx);
    assert_indented(&before, &indented);

    s.editor.update(cx, |view, _| {
        replace(view, "<p>\nul>li\n</p>\n");
        view.model_mut().select_range(9..9, false);
    });
    settle(cx);
    run_command_in("emmet.expand_abbreviation", &["workbench", "editor"], cx);
    let expanded = marked(&s.editor, cx);
    assert!(expanded.contains("<li>|</li>"), "{expanded}");

    // On again, the same editor's Tab expands.
    reload(&s.workbench, |_| {}, cx);
    s.editor.update(cx, |view, _| {
        replace(view, "<p>\n\n</p>\n");
        view.model_mut().select_range(4..4, false);
    });
    settle(cx);
    type_tab("ul>li", cx);
    let expanded = marked(&s.editor, cx);
    assert!(expanded.contains("<li>|</li>"), "{expanded}");
}

/// The window's own `[emmet]`, not the app's, is what both commands read.
#[gpui::test]
fn the_window_s_languages_say_where_it_expands(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<p>\n|\n</p>\n");
    reload(
        &s.workbench,
        |settings| settings.emmet.languages.retain(|name| name != "html"),
        cx,
    );
    cx.simulate_input("ul>li");
    let before = marked(&s.editor, cx);
    run_command_in("emmet.expand_abbreviation", &["workbench", "editor"], cx);
    assert_eq!(marked(&s.editor, cx), before);
    tab(cx);
    assert_indented(&before, &marked(&s.editor, cx));
}

#[gpui::test]
fn a_rust_buffer_indents_until_it_is_made_html(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.rs", "|\n");
    cx.simulate_input("div");
    let before = marked(&s.editor, cx);
    tab(cx);
    assert_indented(&before, &marked(&s.editor, cx));

    s.editor.update(cx, |view, cx| {
        view.set_language(Some("html"), cx);
        replace(view, "\n");
        view.model_mut().select_range(0..0, false);
    });
    settle(cx);
    type_tab("div", cx);
    assert_eq!(marked(&s.editor, cx), "<div>|</div>\n");
}

#[gpui::test]
fn vim_expands_in_insert_mode_and_keeps_its_normal_mode_tab(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<p>\n|\n</p>\n<p>\ndiv\n</p>\n");
    cx.update(|_, cx| set_vim_enabled(cx, true));
    settle(cx);

    // Normal mode: the jumplist, as ctrl-i.
    cx.simulate_keystrokes("shift-g");
    draw(cx);
    let last = marked(&s.editor, cx);
    cx.simulate_keystrokes("ctrl-o");
    draw(cx);
    assert_ne!(marked(&s.editor, cx), last);
    tab(cx);
    assert_eq!(marked(&s.editor, cx), last);

    cx.simulate_keystrokes("ctrl-o i");
    type_tab("ul>li", cx);
    let expanded = marked(&s.editor, cx);
    assert!(expanded.contains("<li>|</li>"), "{expanded}");
}

#[gpui::test]
fn the_completion_menu_s_item_wins_over_expanding(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    // TOML, with no server, offers the open buffers' words; a language
    // added to Emmet's is HTML to it, so `div` there would expand.
    let workbench = s.workbench.clone();
    reload(
        &workbench,
        // Its own `div` would otherwise head the menu.
        |settings| {
            settings.emmet.languages.push("toml".to_owned());
            settings.emmet.completions = false;
        },
        &mut s.cx,
    );
    open_at_end(&mut s, "a.toml", "division = 1\n", false);
    let editor = open_at_end(&mut s, "b.toml", "", false);
    s.until("TOML", |s| {
        editor.read_with(&s.cx, |view, _| view.syntax().is_some())
    });
    s.cx.simulate_keystrokes("d i v");
    wait(&mut s, DELAY);
    s.until("the menu", |s| shown(s, &editor));
    assert_eq!(labels(&s, &editor), ["division"]);
    tab(&mut s.cx);
    assert_eq!(marked(&editor, &mut s.cx), "division|");

    // Without the menu, the same word expands.
    editor.update(&mut s.cx, |view, _| {
        replace(view, "div");
        view.model_mut().select_range(3..3, false);
    });
    s.draw();
    tab(&mut s.cx);
    assert_eq!(marked(&editor, &mut s.cx), "<div>|</div>");
}

#[gpui::test]
fn shown_ghost_text_wins_over_expanding(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<p>\n|\n</p>\n");
    cx.simulate_input("ul>li");
    draw(cx);
    s.editor.update(cx, |view, cx| {
        let caret = view.model().primary_selection().head();
        let origin = Origin::Ai {
            agent: "agent".into(),
            session: "session".into(),
        };
        let ghost = GhostText::new(view.model().snapshot(), caret, " ghost", origin);
        view.set_ghost_text(Some(ghost), cx);
    });
    tab(cx);
    assert_eq!(marked(&s.editor, cx), "<p>\nul>li ghost|\n</p>\n");
}

/// In vim's insert mode the expansion is an undo step of its own, apart from
/// what's typed before and after it, and `.` repeats only what came after.
#[gpui::test]
fn vim_expansion_is_its_own_undo_step_and_dot_repeats_what_follows(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<p>\n|\n</p>\n");
    cx.update(|_, cx| set_vim_enabled(cx, true));
    settle(cx);
    let text = |cx: &mut VisualTestContext| marked(&s.editor, cx).replace('|', "");
    let before = text(cx);

    cx.simulate_keystrokes("i");
    type_tab("ul>li", cx);
    let expanded = text(cx);
    assert!(expanded.contains("<li></li>"), "{expanded}");
    cx.simulate_input("zz");
    cx.simulate_keystrokes("escape");
    draw(cx);
    let typed = expanded.replace("<li></li>", "<li>zz</li>");
    assert_eq!(text(cx), typed);

    // `.` types `zz` again, not the expansion.
    cx.simulate_keystrokes(".");
    draw(cx);
    assert_eq!(text(cx).matches("zz").count(), 2, "{}", text(cx));
    assert_eq!(text(cx).matches("<li>").count(), 1, "{}", text(cx));

    for after in [&typed, &expanded] {
        cx.simulate_keystrokes("u");
        draw(cx);
        assert_eq!(&text(cx), after);
    }
    cx.simulate_keystrokes("u");
    draw(cx);
    let abbreviated = text(cx);
    assert!(abbreviated.contains("ul>li"), "{abbreviated}");
    cx.simulate_keystrokes("u");
    draw(cx);
    assert_eq!(text(cx), before);
}
