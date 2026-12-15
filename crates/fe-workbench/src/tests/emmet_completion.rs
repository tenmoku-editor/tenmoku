//! Emmet's expansion in the completion menu, "Emmet Abbreviation": where
//! Emmet applies, before a server's items for an abbreviation with an
//! operator, accepted through the snippet engine, asked again as it's typed
//! on, and off with `emmet.completions` or the language.

use std::{sync::Arc, time::Duration};

use fe_config::{Settings, SettingsEvent, settings::LspServerSettings};
use fe_editor::completion::CompletionItem;
use fe_gpui::EditorView;
use fe_lsp::fake::Script;
use gpui::{Entity, TestAppContext, VisualTestContext};
use lsp_types::request::{Completion, Request as _};

use super::{
    completion_as_you_type::{DELAY, open_at_end, reply, shown, text, wait},
    draw,
    emmet_tab::{Opened, marked, opened, reload, tab},
    lsp::Lsp,
};

const DETAIL: &str = "Emmet Abbreviation";

/// `ctrl-space`, and what the menu then lists.
fn ask(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<CompletionItem> {
    draw(cx);
    cx.simulate_keystrokes("ctrl-space");
    draw(cx);
    listed(editor, cx)
}

fn listed(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<CompletionItem> {
    editor.read_with(cx, |view, _| view.completion_matches())
}

/// Emmet's item among `items`.
fn emmet(items: &[CompletionItem]) -> Option<&CompletionItem> {
    (items.iter()).find(|item| item.detail.as_deref() == Some(DETAIL))
}

/// `typed` typed at the `|` of `marked_text` in a file `name`: Emmet's item
/// asked for there.
fn offered(
    cx: &mut TestAppContext,
    name: &str,
    marked_text: &str,
    typed: &str,
) -> Option<CompletionItem> {
    let (s, cx) = opened(cx, name, marked_text);
    cx.simulate_input(typed);
    emmet(&ask(&s.editor, cx)).cloned()
}

/// The documentation's count of `<li`s.
fn list_items(item: &CompletionItem) -> usize {
    item.documentation
        .as_deref()
        .map_or(0, |text| text.matches("<li").count())
}

/// The stand-in server serving HTML, alone, with the settings `change` makes.
fn serve_html(s: &mut Lsp, change: impl FnOnce(&mut Settings)) {
    s.write_user_settings(
        "[lsp.servers.rust-analyzer]\nenabled = true\nlanguages = [\"html\"]\n\
         [lsp.servers.css-variables-language-server]\nenabled = false\n",
    );
    let mut settings = Settings::default();
    settings.lsp.servers.insert(
        "rust-analyzer".to_owned(),
        LspServerSettings {
            enabled: true,
            languages: Some(vec!["html".to_owned()]),
            ..LspServerSettings::default()
        },
    );
    settings.lsp.servers.insert(
        "css-variables-language-server".to_owned(),
        LspServerSettings {
            enabled: false,
            ..LspServerSettings::default()
        },
    );
    change(&mut settings);
    let event = SettingsEvent {
        settings: Arc::new(settings),
        previous: Arc::new(Settings::default()),
        diagnostics: Vec::new(),
    };
    let workbench = s.workbench.clone();
    workbench.update(&mut s.cx, |w, cx| w.reload_settings(&event, cx));
    s.draw();
}

/// An HTML file `text` with the server answering `labels`, the caret at its
/// end and the menu asked for.
fn asked_with_server(s: &mut Lsp, text: &str, labels: &[&str]) -> Entity<EditorView> {
    s.fake.set_reply(Completion::METHOD, reply(labels, 0));
    let editor = open_at_end(s, "page.html", text, true);
    s.until("HTML", |s| {
        editor.read_with(&s.cx, |view, _| view.syntax().is_some())
    });
    s.draw();
    s.cx.simulate_keystrokes("ctrl-space");
    s.until("the server's item", |s| {
        let items = editor.read_with(&s.cx, |view, _| view.completion_matches());
        items.iter().any(|item| item.label == labels[0])
    });
    editor
}

#[gpui::test]
fn an_operator_abbreviation_is_first_and_enter_expands_it(cx: &mut TestAppContext) {
    let (s, cx): (Opened, _) = opened(cx, "a.html", "<body>\n|\n</body>\n");
    cx.simulate_input("ul>li.a*2");
    let items = ask(&s.editor, cx);
    let first = &items[0];
    assert_eq!(first.detail.as_deref(), Some(DETAIL));
    assert_eq!(first.label, "ul>li.a*2");
    assert_eq!(first.kind.as_deref(), Some("snippet"));
    assert_eq!(first.group, 0);
    assert_eq!(list_items(first), 2, "{:?}", first.documentation);

    cx.simulate_keystrokes("enter");
    draw(cx);
    let expanded = marked(&s.editor, cx);
    let item = "<li class=\"a\">";
    assert_eq!(expanded.matches(item).count(), 2, "{expanded}");
    let caret = expanded.find('|').unwrap();
    assert!(expanded[..caret].ends_with(item), "{expanded}");
    assert_eq!(expanded[..caret].matches(item).count(), 1, "{expanded}");

    tab(cx);
    let second = marked(&s.editor, cx);
    let caret = second.find('|').unwrap();
    assert!(second[..caret].ends_with(item), "{second}");
    assert_eq!(second[..caret].matches(item).count(), 2, "{second}");
}

#[gpui::test]
fn it_comes_before_the_server_s_items_that_match_better(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    serve_html(&mut s, |_| {});
    // `h2` matches the word `2`.
    let editor = asked_with_server(&mut s, "ul>li.a*2", &["h2"]);
    let items = listed(&editor, &mut s.cx);
    assert_eq!(items[0].detail.as_deref(), Some(DETAIL), "{items:?}");
    assert_eq!(items[1].label, "h2");

    // `lI` scores higher for `li` than any other target does.
    s.cx.simulate_keystrokes("escape");
    s.draw();
    s.cx.update(|_, cx| {
        editor.update(cx, |view, cx| {
            let len = view.model().text().len();
            view.model_mut().select_range(0..len, false);
            view.model_mut().insert("");
            cx.notify();
        })
    });
    s.fake
        .set_reply(Completion::METHOD, reply(&["lI", "li"], 0));
    s.cx.simulate_input("ul>li");
    s.draw();
    s.cx.simulate_keystrokes("ctrl-space");
    s.until("the server's items", |s| {
        let items = editor.read_with(&s.cx, |view, _| view.completion_matches());
        items.iter().any(|item| item.label == "lI")
    });
    let items = listed(&editor, &mut s.cx);
    assert_eq!(items[0].detail.as_deref(), Some(DETAIL), "{items:?}");
    assert_eq!(items[1].label, "lI", "{items:?}");
}

#[gpui::test]
fn a_known_word_is_offered_after_the_server_s_and_an_unknown_one_is_not(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    serve_html(&mut s, |_| {});
    let editor = asked_with_server(&mut s, "div", &["dialog-div"]);
    let items = listed(&editor, &mut s.cx);
    assert_eq!(items[0].label, "dialog-div", "{items:?}");
    let item = emmet(&items).expect("div is known");
    assert_eq!(item.label, "div");
    assert!(
        item.documentation
            .as_deref()
            .unwrap()
            .contains("<div></div>")
    );
}

#[gpui::test]
fn an_unknown_word_is_not_offered(cx: &mut TestAppContext) {
    assert!(offered(cx, "a.html", "<p>\n|\n</p>\n", "foo").is_none());
}

#[gpui::test]
fn css_offers_a_value_in_a_rule(cx: &mut TestAppContext) {
    let item = offered(cx, "a.css", "a {\n  |\n}\n", "m10").expect("offered");
    assert_eq!(item.group, 0);
    let documentation = item.documentation.as_deref().unwrap();
    assert!(documentation.contains("margin: 10px;"), "{documentation}");
}

#[gpui::test]
fn css_offers_nothing_in_a_selector(cx: &mut TestAppContext) {
    assert!(offered(cx, "a.css", "|\na {\n}\n", "m10").is_none());
}

#[gpui::test]
fn tsx_offers_nothing_outside_jsx(cx: &mut TestAppContext) {
    assert!(offered(cx, "a.tsx", "const a = |;\n", "div.a").is_none());
}

#[gpui::test]
fn tsx_offers_class_name_in_jsx_children(cx: &mut TestAppContext) {
    let item = offered(cx, "a.tsx", "const a = <div>|</div>;\n", "p.a").expect("offered");
    let documentation = item.documentation.as_deref().unwrap();
    assert!(documentation.contains("className=\"a\""), "{documentation}");
}

#[gpui::test]
fn completions_off_leaves_the_server_s_item(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    serve_html(&mut s, |settings| settings.emmet.completions = false);
    let editor = asked_with_server(&mut s, "ul>li", &["li"]);
    let items = listed(&editor, &mut s.cx);
    assert!(emmet(&items).is_none(), "{items:?}");
}

#[gpui::test]
fn the_language_removed_leaves_the_server_s_item(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    serve_html(&mut s, |settings| {
        settings.emmet.languages.retain(|name| name != "html");
    });
    let editor = asked_with_server(&mut s, "ul>li", &["li"]);
    let items = listed(&editor, &mut s.cx);
    assert!(emmet(&items).is_none(), "{items:?}");
}

/// Word chars typed with the menu open ask again, the list incomplete.
#[gpui::test]
fn typing_on_with_the_menu_open_updates_the_item(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<p>\n|\n</p>\n");
    cx.simulate_input("ul>li");
    let items = ask(&s.editor, cx);
    assert_eq!(list_items(emmet(&items).expect("offered")), 1);

    // `*` is no part of a word, and asks again all the same.
    cx.simulate_input("*3");
    draw(cx);
    let item = emmet(&listed(&s.editor, cx)).cloned().expect("asked again");
    assert_eq!(item.label, "ul>li*3");
    assert_eq!(list_items(&item), 3);

    // Another digit narrows nothing away: it's asked for again at once.
    cx.simulate_input("0");
    draw(cx);
    let item = emmet(&listed(&s.editor, cx)).cloned().expect("asked again");
    assert_eq!(item.label, "ul>li*30");
    assert_eq!(list_items(&item), 30);
}

/// The operators ask again by themselves, with no quick suggestion to
/// bring the menu back.
#[gpui::test]
fn an_operator_updates_the_item_with_auto_trigger_off(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<p>\n|\n</p>\n");
    reload(
        &s.workbench,
        |settings| settings.editor.completion.auto_trigger = false,
        cx,
    );
    cx.simulate_input("ul>li");
    assert!(emmet(&ask(&s.editor, cx)).is_some());

    cx.simulate_input("*");
    draw(cx);
    cx.simulate_input("3");
    draw(cx);
    let item = emmet(&listed(&s.editor, cx)).cloned().expect("asked again");
    assert_eq!(item.label, "ul>li*3");
    assert_eq!(list_items(&item), 3);

    cx.simulate_input(".a");
    draw(cx);
    let item = emmet(&listed(&s.editor, cx)).cloned().expect("asked again");
    assert_eq!(item.label, "ul>li*3.a");

    // With no menu to begin with, an operator opens none.
    cx.simulate_keystrokes("escape");
    cx.simulate_input("+");
    draw(cx);
    assert!(listed(&s.editor, cx).is_empty());
}

/// An operator typed while the answer to the last one is still awaited.
#[gpui::test]
fn operators_typed_ahead_of_a_slow_server_are_asked_for(cx: &mut TestAppContext) {
    let mut s = Lsp::with_fake_clock(cx, Script::default(), Script::default());
    s.set_trust(true);
    serve_html(&mut s, |settings| {
        settings.editor.completion.auto_trigger = false;
    });
    let editor = asked_with_server(&mut s, "ul>li", &["li"]);

    let slow = Duration::from_secs(1);
    let mut scripted = reply(&["li"], 0);
    scripted.delay = slow;
    s.fake.set_reply(Completion::METHOD, scripted);
    s.cx.simulate_input("*");
    s.cx.simulate_input(">");
    s.cx.simulate_input("a");
    s.draw();
    s.until("the item for all of it", |s| {
        s.clock.advance(slow);
        let items = editor.read_with(&s.cx, |view, _| view.completion_matches());
        emmet(&items).is_some_and(|item| item.label == "ul>li*>a")
    });
}

/// A word not known yet may be once typed on: `di`, then `div`.
#[gpui::test]
fn a_word_typed_into_a_known_one_is_offered(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    serve_html(&mut s, |_| {});
    let editor = asked_with_server(&mut s, "di", &["dialog-div"]);
    assert!(emmet(&listed(&editor, &mut s.cx)).is_none());
    s.cx.simulate_input("v");
    s.until("Emmet's item", |s| {
        let items = editor.read_with(&s.cx, |view, _| view.completion_matches());
        emmet(&items).is_some()
    });
    wait(&mut s, DELAY);
    assert!(shown(&s, &editor));
    assert_eq!(text(&s, &editor), "div");
}

/// The window's `[emmet]`, reloaded, is what the menu reads.
#[gpui::test]
fn the_setting_applies_as_reloaded(cx: &mut TestAppContext) {
    let (s, cx) = opened(cx, "a.html", "<p>\n|\n</p>\n");
    reload(
        &s.workbench,
        |settings| settings.emmet.completions = false,
        cx,
    );
    cx.simulate_input("ul>li");
    assert!(emmet(&ask(&s.editor, cx)).is_none());
    cx.simulate_keystrokes("escape");
    reload(&s.workbench, |_| {}, cx);
    assert!(emmet(&ask(&s.editor, cx)).is_some());
}
