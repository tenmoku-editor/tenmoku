//! Document colours with add-on language servers in the workbench
//! (docs/decisions/q5j03ax2af-lsp-add-on-servers.md §5, §7 "Colours"): one
//! stylesheet on vscode-css-language-server, its primary, and on an add-on
//! beside it, each a fake of its own. In `auto` the merged server colours
//! show when the lead has some, else the built-in ones with the add-on's
//! laid over them; `never` shows the servers' alone and `always` the
//! built-in ones alone. A colour an add-on's index changes shows at its
//! next poll with no edit.

use std::time::Duration;

use fe_config::settings::DefaultColorDecorators;
use fe_gpui::{ColorSwatch, EditorView};
use fe_lsp::fake::{FakeServer, Reply, Scripted};
use gpui::{Entity, TestAppContext};
use lsp_types::{
    ColorProviderCapability, FileChangeType, ServerCapabilities,
    notification::{DidChangeWatchedFiles, Notification as _},
    request::RegisterCapability,
};
use serde_json::{Value, json};

use super::lsp_add_ons::{ADD_ON, AddOns, REPOLL, STYLE, script};

const COLORS: &str = "textDocument/documentColor";
const PRESENTATION: &str = "textDocument/colorPresentation";
const TEXT: &str = "a { color: #ff0000; b: var(--x); c: #00ff00; }\n";

const RED: [f32; 4] = [1., 0., 0., 1.];
const GREEN: [f32; 4] = [0., 1., 0., 1.];
const BLUE: [f32; 4] = [0., 0., 1., 1.];
const GREY: [f32; 4] = [0.5, 0.5, 0.5, 1.];

fn provides(capabilities: &mut ServerCapabilities) {
    capabilities.color_provider = Some(ColorProviderCapability::Simple(true));
}

fn nothing(_: &mut ServerCapabilities) {}

/// Where `needle` starts in [`TEXT`].
fn at(needle: &str) -> usize {
    TEXT.find(needle).unwrap()
}

/// A reply with a colour over each `(needle, colour)` of [`TEXT`].
fn answer(colours: &[(&str, [f32; 4])]) -> Reply {
    let colours: Vec<Value> = (colours.iter())
        .map(|(needle, [red, green, blue, alpha])| {
            let start = at(needle);
            let end = start + needle.len();
            json!({
                "range": {
                    "start": { "line": 0, "character": start },
                    "end": { "line": 0, "character": end },
                },
                "color": { "red": red, "green": green, "blue": blue, "alpha": alpha },
            })
        })
        .collect();
    Reply::Result(json!(colours))
}

fn set(fake: &FakeServer, colours: &[(&str, [f32; 4])]) {
    fake.set_reply(COLORS, Scripted::now(answer(colours)));
}

fn shown(s: &AddOns, editor: &Entity<EditorView>) -> Vec<(usize, [f32; 4])> {
    editor.read_with(&s.cx, |view, _| {
        (view.color_swatches().into_iter())
            .map(|ColorSwatch { offset, rgba }| (offset, rgba))
            .collect()
    })
}

fn set_mode(s: &mut AddOns, mode: DefaultColorDecorators) {
    let workbench = s.workbench.clone();
    workbench.update(&mut s.cx, |workbench, cx| {
        workbench.set_default_color_decorators(mode, cx)
    });
    s.draw();
}

/// A workbench on [`TEXT`] in `mode`, the stylesheet open on both servers.
fn setup(
    cx: &mut TestAppContext,
    primary: fn(&mut ServerCapabilities),
    mode: DefaultColorDecorators,
    prime: impl FnOnce(&AddOns),
) -> (AddOns, Entity<EditorView>) {
    let mut s = AddOns::new(cx, script(primary), script(provides), false);
    std::fs::write(s.path(STYLE), TEXT).unwrap();
    set_mode(&mut s, mode);
    prime(&s);
    let editor = s.open_style();
    (s, editor)
}

fn asked(s: &AddOns) -> usize {
    AddOns::asked(&s.add_on, COLORS).len()
}

#[gpui::test]
fn auto_with_lead_colours_shows_only_merged_server_colours(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, provides, DefaultColorDecorators::Auto, |s| {
        // The lead's colour is not the built-in's, and the other `#00ff00`
        // is the lead's to leave out.
        set(&s.primary, &[("#ff0000", BLUE)]);
        set(&s.add_on, &[("var(--x)", GREY)]);
    });
    s.wait(Duration::from_millis(600));
    s.until("both servers' colours", |s| shown(s, &editor).len() == 2);
    assert_eq!(
        shown(&s, &editor),
        [(at("#ff0000"), BLUE), (at("var(--x)"), GREY)]
    );
}

#[gpui::test]
fn auto_without_lead_colours_overlays_add_on_on_built_in(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, nothing, DefaultColorDecorators::Auto, |s| {
        // The add-on's colour covers the first built-in one.
        set(&s.add_on, &[("#ff0000", BLUE), ("var(--x)", GREY)]);
    });
    s.wait(Duration::from_millis(600));
    s.until("the overlay", |s| shown(s, &editor).len() == 3);
    assert_eq!(
        shown(&s, &editor),
        [
            (at("#ff0000"), BLUE),
            (at("var(--x)"), GREY),
            (at("#00ff00"), GREEN),
        ]
    );
}

#[gpui::test]
fn never_shows_only_the_server_colours(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, nothing, DefaultColorDecorators::Never, |s| {
        set(&s.add_on, &[("var(--x)", GREY)]);
    });
    s.wait(Duration::from_millis(600));
    s.until("the add-on's colour", |s| shown(s, &editor).len() == 1);
    assert_eq!(shown(&s, &editor), [(at("var(--x)"), GREY)]);
}

#[gpui::test]
fn always_shows_only_the_built_in_colours_and_asks_nothing(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, provides, DefaultColorDecorators::Always, |s| {
        set(&s.primary, &[("#ff0000", BLUE)]);
        set(&s.add_on, &[("var(--x)", GREY)]);
    });
    s.wait(Duration::from_millis(600));
    s.until("the built-in colours", |s| shown(s, &editor).len() == 2);
    assert_eq!(
        shown(&s, &editor),
        [(at("#ff0000"), RED), (at("#00ff00"), GREEN)]
    );
    assert_eq!(asked(&s), 0);
    assert!(AddOns::asked(&s.primary, COLORS).is_empty());
}

#[gpui::test]
fn scan_ending_after_start_shows_at_next_poll_with_no_edit(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, nothing, DefaultColorDecorators::Never, |s| {
        // Its scan hasn't ended when the colours are first asked for.
        set(&s.add_on, &[]);
    });
    s.wait(Duration::from_millis(600));
    assert!(shown(&s, &editor).is_empty());
    let before = asked(&s);

    set(&s.add_on, &[("var(--x)", GREY)]);
    s.wait(Duration::from_millis(600));
    assert!(shown(&s, &editor).is_empty());
    assert_eq!(asked(&s), before);
    s.clock.advance(REPOLL);
    s.until("the polled colour", |s| shown(s, &editor).len() == 1);
    assert_eq!(shown(&s, &editor), [(at("var(--x)"), GREY)]);
    assert_eq!(asked(&s), before + 1);
}

#[gpui::test]
fn watched_change_after_rest_shows_at_next_poll(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, nothing, DefaultColorDecorators::Never, |s| {
        set(&s.add_on, &[("var(--x)", GREY)]);
    });
    s.wait(Duration::from_millis(600));
    s.until("the first colour", |s| shown(s, &editor).len() == 1);
    // The add-on watches stylesheets.
    s.add_on
        .request::<RegisterCapability>(lsp_types::RegistrationParams {
            registrations: vec![lsp_types::Registration {
                id: "watch".into(),
                method: DidChangeWatchedFiles::METHOD.into(),
                register_options: Some(json!({ "watchers": [{ "globPattern": "**/*.css" }] })),
            }],
        })
        .unwrap();
    let before = asked(&s);

    // A change on disk: the add-on is told, and asked again after the
    // rest, but its index hasn't caught up: it still answers the old.
    let path = s.path(STYLE);
    s.workbench.read_with(&s.cx, |workbench, _| {
        let manager = workbench.lsp.manager().expect("a manager");
        (manager.lock().unwrap()).files_changed(vec![(path, FileChangeType::CHANGED)]);
    });
    s.until("the add-on asked again", |s| {
        s.wait(Duration::from_millis(300));
        asked(s) > before
    });
    assert_eq!(shown(&s, &editor), [(at("var(--x)"), GREY)]);

    // It catches up later, with no edit: the next poll shows it.
    set(&s.add_on, &[("var(--x)", BLUE)]);
    s.wait(Duration::from_millis(600));
    assert_eq!(shown(&s, &editor), [(at("var(--x)"), GREY)]);
    s.clock.advance(REPOLL);
    s.until("the polled colour", |s| {
        shown(s, &editor) == [(at("var(--x)"), BLUE)]
    });
}

#[gpui::test]
fn hidden_buffer_is_not_polled(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, nothing, DefaultColorDecorators::Never, |s| {
        set(&s.add_on, &[("var(--x)", GREY)]);
    });
    s.wait(Duration::from_millis(600));
    s.until("the colour", |s| shown(s, &editor).len() == 1);
    let before = asked(&s);

    // Another tab in front, the stylesheet's still open but not shown.
    s.open("src/theme.scss");
    for _ in 0..2 {
        s.clock.advance(REPOLL);
        s.wait(Duration::from_millis(600));
    }
    assert_eq!(asked(&s), before);

    // Shown again, it is asked at once.
    s.open(STYLE);
    s.until("the colours asked again", |s| asked(s) > before);
    s.until("the colour", |s| shown(s, &editor).len() == 1);
}

#[gpui::test]
fn equal_answer_does_not_repaint(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, nothing, DefaultColorDecorators::Never, |s| {
        set(&s.add_on, &[("var(--x)", GREY)]);
    });
    s.wait(Duration::from_millis(600));
    s.until("the colour", |s| shown(s, &editor).len() == 1);
    let before = asked(&s);
    let repaints = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = repaints.clone();
    let _watch =
        s.cx.update(|_, cx| cx.observe(&editor, move |_, _| counted.set(counted.get() + 1)));

    // The poll asks again and gets the same answer.
    s.clock.advance(REPOLL);
    s.until("the poll", |s| asked(s) > before);
    s.draw();
    assert_eq!(shown(&s, &editor), [(at("var(--x)"), GREY)]);
    assert_eq!(repaints.get(), 0);
}

#[gpui::test]
fn add_on_poll_asks_only_the_add_on_and_keeps_the_lead_colours(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, provides, DefaultColorDecorators::Auto, |s| {
        set(&s.primary, &[("#ff0000", BLUE)]);
        set(&s.add_on, &[("var(--x)", GREY)]);
    });
    s.wait(Duration::from_millis(600));
    s.until("both servers' colours", |s| shown(s, &editor).len() == 2);
    let (lead, add_on) = (AddOns::asked(&s.primary, COLORS).len(), asked(&s));

    // The lead would now fail, and the add-on's index changed: only the
    // add-on is asked, and the lead's colour stays.
    s.primary.set_reply(
        COLORS,
        Scripted::now(Reply::Error {
            code: -32603,
            message: "no".into(),
        }),
    );
    set(&s.add_on, &[("var(--x)", GREEN)]);
    s.clock.advance(REPOLL);
    s.until("the polled colour", |s| {
        shown(s, &editor) == [(at("#ff0000"), BLUE), (at("var(--x)"), GREEN)]
    });
    assert_eq!(asked(&s), add_on + 1);
    assert_eq!(AddOns::asked(&s.primary, COLORS).len(), lead);
}

#[gpui::test]
fn presentations_go_to_the_owner_and_not_after_it_restarts(cx: &mut TestAppContext) {
    let (mut s, editor) = setup(cx, provides, DefaultColorDecorators::Auto, |s| {
        set(&s.primary, &[("#ff0000", BLUE)]);
        set(&s.add_on, &[("var(--x)", GREY)]);
        s.add_on.set_reply(
            PRESENTATION,
            Scripted::now(Reply::Result(json!([{ "label": "grey" }]))),
        );
    });
    s.wait(Duration::from_millis(600));
    s.until("both servers' colours", |s| shown(s, &editor).len() == 2);
    let buffer = editor.read_with(&s.cx, |view, _| view.model().buffer().id());
    let ask = |s: &mut AddOns| {
        s.workbench.read_with(&s.cx, |workbench, _| {
            workbench.color_presentations_at(buffer, at("var(--x)"))
        })
    };

    // The add-on's colour is presented by the add-on alone.
    let presentations = futures::executor::block_on(ask(&mut s).expect("a colour there"));
    assert_eq!(presentations.unwrap()[0].label, "grey");
    assert_eq!(AddOns::asked(&s.add_on, PRESENTATION).len(), 1);
    assert!(AddOns::asked(&s.primary, PRESENTATION).is_empty());

    // It restarts: its colours are no longer its to present.
    let root = s.root.clone();
    s.workbench.update(&mut s.cx, |workbench, _| {
        let manager = workbench.lsp.manager().expect("a manager");
        let restarted = manager.lock().unwrap().restart(ADD_ON, &root);
        assert!(matches!(restarted, Ok(Some(_))), "{restarted:?}");
    });
    let late = futures::executor::block_on(ask(&mut s).expect("a colour there"));
    assert!(late.is_err(), "{late:?}");
    assert_eq!(AddOns::asked(&s.add_on, PRESENTATION).len(), 1);
    assert!(AddOns::asked(&s.primary, PRESENTATION).is_empty());
}
