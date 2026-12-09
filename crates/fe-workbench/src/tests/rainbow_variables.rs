//! Rainbow variables in a real workbench, on a paused clock: from a
//! TypeScript grammar's highlights, from a server's semantic tokens, and
//! none at the default.

use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use fe_config::EditorPalette;
use fe_editor::decorations::{DecorationKind, rainbow_variable};
use fe_gpui::{EditorTheme, EditorView};
use fe_lsp::fake::{InitializeReply, Reply, Script, Scripted, initialize_result};
use fe_syntax::Highlight;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use lsp_types::{
    PositionEncodingKind, SemanticTokenModifier, SemanticTokenType, SemanticTokensFullOptions,
    SemanticTokensLegend, SemanticTokensOptions, SemanticTokensServerCapabilities,
    ServerCapabilities,
};
use serde_json::json;
use tempfile::TempDir;

use crate::{Launch, Workbench, spell_squiggles::REST, tests::lsp::Lsp};

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Long enough for the language to load, the parse to land and the marks
/// to be found.
pub(crate) fn settle(cx: &mut VisualTestContext) {
    draw(cx);
    for _ in 0..8 {
        cx.executor().advance_clock(REST);
        cx.run_until_parked();
        draw(cx);
    }
}

pub(crate) fn workbench(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = crate::tests::open(cx, launch);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    (workbench, cx)
}

pub(crate) fn write(dir: &TempDir, name: &str, text: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, text).unwrap();
    path
}

pub(crate) fn open(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    settle(cx);
    workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("the file is shown")
}

fn turn_on(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    workbench.update(cx, |workbench, cx| {
        workbench.rainbow_variables = true;
        cx.notify();
    });
}

/// Each `Foreground` decoration in `editor`, or each `SyntaxUnderline` one
/// if `underlines`, whose highlight name is a rainbow colour: its range, the
/// text under it and the name, in order.
pub(crate) fn rainbow(
    editor: &Entity<EditorView>,
    underlines: bool,
    cx: &mut VisualTestContext,
) -> Vec<(Range<usize>, String, String)> {
    editor.read_with(cx, |view, _| {
        let model = view.model();
        let text = model.text().to_string();
        let mut found: Vec<_> = (model.decorations(0..text.len()).into_iter())
            .filter_map(|item| match (item.kind, underlines) {
                (DecorationKind::Foreground(name), false)
                | (DecorationKind::SyntaxUnderline(name), true) => {
                    Some((item.range, name.to_string()))
                }
                _ => None,
            })
            .filter(|(_, name)| name.starts_with("variable.rainbow."))
            .map(|(range, name)| (range.clone(), text[range].to_owned(), name))
            .collect();
        found.sort_by_key(|(range, _, _)| range.start);
        found
    })
}

/// The text of each rainbow mark, with its colour's name.
pub(crate) fn named(found: &[(Range<usize>, String, String)]) -> Vec<(&str, &str)> {
    (found.iter())
        .map(|(_, text, name)| (text.as_str(), name.as_str()))
        .collect()
}

pub(crate) const TYPESCRIPT: &str = "\
const LIMIT = 10;
let count = 0;
class Box {
  size = 1;
  grow(by: number) {
    this.size += by;
    return this.size + count + LIMIT;
  }
}
function add(step: number, count: number) {
  const total = step + count;
  return total;
}
";

#[gpui::test]
fn typescript_locals_and_parameters_take_their_names_colours(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "a.ts", TYPESCRIPT);
    let (workbench, cx) = workbench(cx);
    turn_on(&workbench, cx);
    let editor = open(&workbench, &path, cx);
    let found = rainbow(&editor, false, cx);
    assert_eq!(named(&found), want_in_order());
    // The same name is the same colour, wherever it is.
    for (_, text, name) in &found {
        assert_eq!(name, rainbow_variable(text), "{text}");
    }
    // Fields, constants, classes, methods and functions keep their colours.
    for (_, text, _) in &found {
        assert!(
            !["LIMIT", "size", "Box", "grow", "add", "this"].contains(&text.as_str()),
            "{text}"
        );
    }
}

/// Every local and parameter of [`TYPESCRIPT`], in order, with the colour
/// its name hashes to.
pub(crate) fn want_in_order() -> Vec<(&'static str, &'static str)> {
    [
        "count", "by", "by", "count", "step", "count", "total", "step", "count", "total",
    ]
    .into_iter()
    .map(|name| (name, rainbow_variable(name)))
    .collect()
}

#[gpui::test]
fn none_at_the_default(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "a.ts", TYPESCRIPT);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert!(workbench.read_with(cx, |workbench, _| {
        !crate::rainbow_variables::rainbow_variables_enabled(workbench)
    }));
    assert_eq!(rainbow(&editor, false, cx), []);
    assert_eq!(rainbow(&editor, true, cx), []);

    // On, then off again: they come and go.
    turn_on(&workbench, cx);
    settle(cx);
    assert!(!rainbow(&editor, false, cx).is_empty());
    workbench.update(cx, |workbench, cx| {
        workbench.rainbow_variables = false;
        cx.notify();
    });
    settle(cx);
    assert_eq!(rainbow(&editor, false, cx), []);
}

/// Each `SyntaxUnderline` in `editor` named nothing, which takes the
/// colour its text is drawn in: its range and the text under it, in order.
fn following(
    editor: &Entity<EditorView>,
    cx: &mut VisualTestContext,
) -> Vec<(Range<usize>, String)> {
    editor.read_with(cx, |view, _| {
        let model = view.model();
        let text = model.text().to_string();
        let mut found: Vec<_> = (model.decorations(0..text.len()).into_iter())
            .filter(|item| matches!(&item.kind, DecorationKind::SyntaxUnderline(name) if name.is_empty()))
            .map(|item| (item.range.clone(), text[item.range].to_owned()))
            .collect();
        found.sort_by_key(|(range, _)| range.start);
        found
    })
}

const REASSIGNED: &str =
    "let count = 0;\ncount += 1;\nfunction f(p: number) {\n  p = 2;\n  return p;\n}\n";

/// C4 (T2200): a reassigned name's underline is drawn in its rainbow colour.
/// It has no colour of its own, so it's drawn in the colour its text is
/// (syntax_underline_color_tests.rs): the rainbow colour over each, which the
/// theme gives it, not `variable`'s. Under a name a server's tokens colour
/// otherwise, it would take that colour, never one of its own.
#[gpui::test]
fn a_reassigned_names_underline_takes_its_rainbow_colour(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "b.ts", REASSIGNED);
    let (workbench, cx) = workbench(cx);
    turn_on(&workbench, cx);
    let editor = open(&workbench, &path, cx);
    let underlined = following(&editor, cx);
    let texts: Vec<&str> = underlined.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(texts, ["count", "count", "p", "p", "p"]);
    assert_eq!(
        rainbow(&editor, true, cx),
        [],
        "none has a colour of its own"
    );
    // Over the same text, the rainbow foreground it's drawn in.
    let coloured = rainbow(&editor, false, cx);
    for (range, text) in &underlined {
        let name = rainbow_variable(text).to_owned();
        let item = (range.clone(), text.clone(), name);
        assert!(coloured.contains(&item), "{item:?} in {coloured:?}");
    }
    // The theme draws that name in its rainbow colour.
    let theme = cx.update(|_, cx| EditorTheme::default_dark(cx));
    let palette = EditorPalette::fastedit_dark();
    for (_, text) in &underlined {
        let name = rainbow_variable(text);
        let highlight = Highlight::from_capture(name).unwrap();
        assert_eq!(highlight.name(), name);
        let want = palette.syntax_color(name).expect("Yohen sets it");
        let drawn = theme.syntax_color(highlight).expect("a colour");
        assert_eq!(drawn, want_rgba(want).into(), "{name}");
    }

    // Off, they're `variable`'s and `variable.parameter`'s again.
    workbench.update(cx, |workbench, cx| {
        workbench.rainbow_variables = false;
        cx.notify();
    });
    settle(cx);
    assert_eq!(following(&editor, cx), []);
    let names: Vec<String> = editor.read_with(cx, |view, _| {
        let model = view.model();
        (model.decorations(0..model.text().len()).into_iter())
            .filter_map(|item| match item.kind {
                DecorationKind::SyntaxUnderline(name) => Some(name.to_string()),
                _ => None,
            })
            .collect()
    });
    assert_eq!(
        names,
        [
            "variable",
            "variable",
            "variable.parameter",
            "variable.parameter",
            "variable.parameter"
        ]
    );
}

/// Deleting the text a search for reassigned names was started on, as it
/// runs and lands: the marks follow, nothing panics.
#[gpui::test]
fn deleting_reassigned_names_while_they_are_found(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "b.ts", REASSIGNED);
    let (workbench, cx) = workbench(cx);
    turn_on(&workbench, cx);
    let editor = open(&workbench, &path, cx);
    // Add a reassigned name, and once the search for it has started, delete
    // all but the first row.
    editor.update(cx, |view, cx| {
        view.model_mut().select_range(0..0, false);
        view.model_mut()
            .insert("let longer_name = 1;\nlonger_name = 2;\n");
        cx.notify();
    });
    draw(cx);
    cx.executor().advance_clock(REST);
    editor.update(cx, |view, cx| {
        let len = view.model().text().len();
        let first = view.model().text().to_string().find('\n').unwrap() + 1;
        view.model_mut().select_range(first..len, false);
        view.model_mut().insert("");
        cx.notify();
    });
    settle(cx);
    let text = editor.read_with(cx, |view, _| view.model().text().to_string());
    assert_eq!(text, "let longer_name = 1;\n");
    for (range, _) in following(&editor, cx) {
        assert!(range.end <= text.len(), "{range:?}");
    }
}

fn want_rgba(color: fe_config::Color) -> gpui::Rgba {
    gpui::Rgba {
        r: f32::from(color.r()) / 255.,
        g: f32::from(color.g()) / 255.,
        b: f32::from(color.b()) / 255.,
        a: f32::from(color.a()) / 255.,
    }
}

const FULL: &str = "textDocument/semanticTokens/full";
const POLL: Duration = Duration::from_millis(20);

/// `step` a parameter, `total` a mutable variable, `LIMIT` a readonly one
/// (a constant) and `size` a property.
const RUST: &str = "fn f(step: u32) { let total = step + LIMIT + s.size; }\n";

fn script() -> Script {
    let mut init = initialize_result(Some(PositionEncodingKind::UTF8));
    init.capabilities = ServerCapabilities {
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
            SemanticTokensOptions {
                legend: SemanticTokensLegend {
                    token_types: vec![
                        SemanticTokenType::VARIABLE,
                        SemanticTokenType::PARAMETER,
                        SemanticTokenType::PROPERTY,
                    ],
                    token_modifiers: vec![
                        SemanticTokenModifier::READONLY,
                        SemanticTokenModifier::new("mutable"),
                    ],
                },
                full: Some(SemanticTokensFullOptions::Delta { delta: Some(true) }),
                ..Default::default()
            },
        )),
        ..init.capabilities
    };
    Script {
        initialize: InitializeReply::Result(Box::new(init)),
        ..Script::default()
    }
}

/// The tokens of [`RUST`], as the protocol packs them: each a line delta,
/// a start delta, a length, a type and its modifier bits.
fn tokens() -> Vec<u32> {
    let mut data = Vec::new();
    let (mut last, mut from) = (0, 0);
    for (word, kind, modifiers) in [
        ("step", 1, 0),
        ("total", 0, 0b10),
        ("step", 1, 0),
        ("LIMIT", 0, 0b01),
        ("size", 2, 0),
    ] {
        let start = from + RUST[from..].find(word).unwrap();
        data.extend([0, (start - last) as u32, word.len() as u32, kind, modifiers]);
        last = start;
        from = start + word.len();
    }
    data
}

/// A workbench, rainbow variables on, showing [`RUST`] with a server's
/// tokens for it, and its editor.
fn semantic(cx: &mut TestAppContext) -> (Lsp, Entity<EditorView>) {
    let mut s = Lsp::with_fake_clock(cx, script(), Script::default());
    fs::write(s.root.join("src/main.rs"), RUST).unwrap();
    s.fake.set_reply(
        FULL,
        Scripted::now(Reply::Result(json!({ "resultId": "1", "data": tokens() }))),
    );
    let workbench = s.workbench.clone();
    turn_on(&workbench, &mut s.cx);
    s.set_trust(true);
    s.open("src/main.rs");
    let main = s.uri("src/main.rs");
    s.fake
        .wait_for_document(&main, "didOpen", |r| r.is_some_and(|r| r.open));
    let editor = (s.workbench)
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .expect("main.rs is shown");
    s.cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    s.until("the tokens", |s| {
        if s.clock.sleeping().iter().any(|left| *left <= POLL) {
            s.clock.advance(POLL);
        }
        s.cx.executor().advance_clock(Duration::from_millis(250));
        let buffer = editor.read_with(&s.cx, |view, _| view.model().buffer().id());
        s.workbench
            .read_with(&s.cx, |w, _| w.shows_semantic_tokens(buffer))
    });
    // The grammar's marks, had they landed, go with the server's answer.
    rest(&mut s);
    (s, editor)
}

fn rest(s: &mut Lsp) {
    for _ in 0..8 {
        s.cx.executor().advance_clock(REST);
        s.draw();
    }
}

/// [`RUST`]'s locals and parameters, each in its rainbow colour.
fn semantic_rainbow() -> [(&'static str, &'static str); 3] {
    [
        ("step", rainbow_variable("step")),
        ("total", rainbow_variable("total")),
        ("step", rainbow_variable("step")),
    ]
}

#[gpui::test]
fn semantic_variables_and_parameters_take_their_names_colours(cx: &mut TestAppContext) {
    let (mut s, editor) = semantic(cx);
    let found = rainbow(&editor, false, &mut s.cx);
    assert_eq!(
        named(&found),
        semantic_rainbow(),
        "once each: constants and properties keep their colours"
    );
    // `total`'s `mutable` underline is drawn in its rainbow colour.
    assert_eq!(
        named(&rainbow(&editor, true, &mut s.cx)),
        [("total", rainbow_variable("total"))]
    );
}

/// Turning rainbow variables off and on again recolours the tokens shown at
/// once, without the server: one that now answers nothing, or fails, can't
/// leave the old colours.
#[gpui::test]
fn turning_them_off_and_on_recolours_the_tokens_shown_without_asking(cx: &mut TestAppContext) {
    let (mut s, editor) = semantic(cx);
    assert_eq!(
        named(&rainbow(&editor, false, &mut s.cx)),
        semantic_rainbow()
    );
    for (reply, flag) in [
        (Reply::Result(serde_json::Value::Null), false),
        (
            Reply::Error {
                code: -32603,
                message: "down".into(),
            },
            true,
        ),
        (Reply::Result(serde_json::Value::Null), false),
    ] {
        s.fake.set_reply(FULL, Scripted::now(reply));
        let workbench = s.workbench.clone();
        workbench.update(&mut s.cx, |workbench, cx| {
            workbench.rainbow_variables = flag;
            cx.notify();
        });
        s.draw();
        let want: &[(&str, &str)] = match flag {
            true => &semantic_rainbow(),
            false => &[],
        };
        assert_eq!(named(&rainbow(&editor, false, &mut s.cx)), want, "{flag}");
        let underlined = named(&rainbow(&editor, true, &mut s.cx)).len();
        assert_eq!(underlined, usize::from(flag), "{flag}");
        rest(&mut s);
        assert_eq!(named(&rainbow(&editor, false, &mut s.cx)), want, "{flag}");
    }
}

/// After an edit the server answers nothing for, or fails, turning rainbow
/// variables off and on recolours the tokens where they now lie, each named
/// by the text it now covers.
#[gpui::test]
fn turning_them_off_and_on_after_an_edit_recolours_the_tokens_where_they_are(
    cx: &mut TestAppContext,
) {
    let (mut s, editor) = semantic(cx);
    s.fake
        .set_reply(FULL, Scripted::now(Reply::Result(serde_json::Value::Null)));
    editor.update(&mut s.cx, |view, cx| {
        view.model_mut().select_range(0..0, false);
        view.model_mut().insert("// moved down\n");
        cx.notify();
    });
    rest(&mut s);
    let text = editor.read_with(&s.cx, |view, _| view.model().text().to_string());
    assert!(text.starts_with("// moved down\nfn f(step"), "{text}");
    assert_eq!(
        named(&rainbow(&editor, false, &mut s.cx)),
        semantic_rainbow()
    );
    let offset = "// moved down\n".len();
    let starts = |s: &mut Lsp| -> Vec<usize> {
        (rainbow(&editor, false, &mut s.cx).into_iter())
            .map(|(range, _, _)| range.start - offset)
            .collect()
    };
    let before = starts(&mut s);
    for (reply, flag) in [
        (Reply::Result(serde_json::Value::Null), false),
        (
            Reply::Error {
                code: -32603,
                message: "down".into(),
            },
            true,
        ),
    ] {
        s.fake.set_reply(FULL, Scripted::now(reply));
        let workbench = s.workbench.clone();
        workbench.update(&mut s.cx, |workbench, cx| {
            workbench.rainbow_variables = flag;
            cx.notify();
        });
        s.draw();
        let want: &[(&str, &str)] = match flag {
            true => &semantic_rainbow(),
            false => &[],
        };
        assert_eq!(named(&rainbow(&editor, false, &mut s.cx)), want, "{flag}");
        assert_eq!(
            named(&rainbow(&editor, true, &mut s.cx)).len(),
            usize::from(flag),
            "{flag}: total's underline"
        );
        rest(&mut s);
        assert_eq!(named(&rainbow(&editor, false, &mut s.cx)), want, "{flag}");
    }
    assert_eq!(starts(&mut s), before, "where they lie in the edited text");
    // Off again, the token's own colours are as they were.
    let workbench = s.workbench.clone();
    workbench.update(&mut s.cx, |workbench, cx| {
        workbench.rainbow_variables = false;
        cx.notify();
    });
    s.draw();
    let names: Vec<String> = editor.read_with(&s.cx, |view, _| {
        let model = view.model();
        (model.decorations(0..model.text().len()).into_iter())
            .filter_map(|item| match item.kind {
                DecorationKind::Foreground(name) | DecorationKind::SyntaxUnderline(name) => {
                    Some(name.to_string())
                }
                _ => None,
            })
            .filter(|name| name.starts_with("variable"))
            .collect()
    });
    assert!(
        names
            .iter()
            .all(|name| !name.starts_with("variable.rainbow.")),
        "{names:?}"
    );
    assert!(
        names.contains(&"variable.parameter".to_owned()),
        "{names:?}"
    );
}

/// A name edited while rainbow variables are on, its server answering
/// nothing for the edit, takes its new name's colour at once, and its
/// underline with it.
#[gpui::test]
fn a_name_edited_takes_its_new_names_colour_without_an_answer(cx: &mut TestAppContext) {
    let (mut s, editor) = semantic(cx);
    s.fake
        .set_reply(FULL, Scripted::now(Reply::Result(serde_json::Value::Null)));
    // `total` with a letter inside, so its token stretches over it, hashing to
    // another colour.
    let renamed = ('a'..='z')
        .map(|letter| format!("to{letter}tal"))
        .find(|name| rainbow_variable(name) != rainbow_variable("total"))
        .unwrap();
    let at = RUST.find("total").unwrap() + 2;
    editor.update(&mut s.cx, |view, cx| {
        view.model_mut().select_range(at..at, false);
        view.model_mut().insert(&renamed[2..3]);
        cx.notify();
    });
    s.draw();
    let want = [
        ("step", rainbow_variable("step")),
        (renamed.as_str(), rainbow_variable(&renamed)),
        ("step", rainbow_variable("step")),
    ];
    assert_eq!(named(&rainbow(&editor, false, &mut s.cx)), want);
    assert_eq!(
        named(&rainbow(&editor, true, &mut s.cx)),
        [(renamed.as_str(), rainbow_variable(&renamed))]
    );
    // Still so once the server has answered nothing.
    rest(&mut s);
    assert_eq!(named(&rainbow(&editor, false, &mut s.cx)), want);
}

/// A file over its language's parse limit is highlighted in a window around
/// what's shown, never in full: the window's variables and parameters are
/// those drawn, all its rows will have until it's parsed again.
#[test]
fn a_window_of_a_file_too_big_to_parse_has_its_marks() {
    let language = fe_syntax::language_by_name("typescript").unwrap();
    let row = "function add(step: number) { return step; }\n";
    let text = row.repeat(language.parse_limit() / row.len() + 1);
    let buffer = fe_buffer::Buffer::new(&text);
    let mut syntax = fe_syntax::Syntax::new(language, buffer.current());
    syntax.finish(syntax.window_job(0..row.len() * 4).unwrap().run());
    assert!(syntax.tree().is_none() && syntax.window().is_some());
    let rows = std::slice::from_ref(&(0..2));
    let (items, complete) = crate::rainbow_variables::marks(&syntax, buffer.text(), rows);
    assert!(complete, "a window's highlights are all it will have");
    let found: Vec<(&str, String)> = (items.iter())
        .map(|item| match &item.kind {
            DecorationKind::Foreground(name) => (&text[item.range.clone()], name.to_string()),
            other => panic!("{other:?}"),
        })
        .collect();
    let want = (rainbow_variable("step").to_owned(), 4);
    assert_eq!(found.len(), want.1, "{found:?}");
    assert!(
        found
            .iter()
            .all(|(text, name)| *text == "step" && *name == want.0),
        "{found:?}"
    );
}

/// What a look shows: marks found while a parse is behind wait for it, and
/// are looked at again; unfinished highlights show as drawn and are looked
/// at again; out of tries the rows count as done until the next change or
/// parse.
#[test]
fn a_look_shows_what_it_can_and_looks_again_while_it_may() {
    use crate::rainbow_variables::{RETRIES, outcome, rainbow_decoration};
    let some = || vec![rainbow_decoration(0..4, "step")];
    let shown = |(items, done): (Option<Vec<_>>, bool)| (items.map(|it| it.len()), done);
    assert_eq!(shown(outcome(None, 0)), (None, false));
    assert_eq!(shown(outcome(None, RETRIES)), (Some(0), true));
    assert_eq!(shown(outcome(Some((some(), false)), 0)), (Some(1), false));
    assert_eq!(
        shown(outcome(Some((some(), false)), RETRIES)),
        (Some(1), true)
    );
    assert_eq!(shown(outcome(Some((some(), true)), 0)), (Some(1), true));
}

/// A parse landing for the version already looked at changes what the marks
/// are found for, so rows found while it was behind, even out of tries, are
/// looked at again; a window parsed as the view scrolls does too.
#[test]
fn a_parse_landing_has_the_rows_looked_at_again() {
    use crate::rainbow_variables::parse_of;
    let language = fe_syntax::language_by_name("typescript").unwrap();
    let mut buffer = fe_buffer::Buffer::new(TYPESCRIPT);
    let mut syntax = fe_syntax::Syntax::new(language, buffer.current());
    syntax.finish(syntax.parse_job().run());
    let parsed = parse_of(&syntax);
    buffer.edit([(0..0, "let fresh = 1;\n")], fe_buffer::Origin::User);
    syntax.edit(buffer.current());
    let behind = parse_of(&syntax);
    assert_ne!(behind, parsed, "an edit");
    syntax.finish(syntax.parse_job().run());
    let landed = parse_of(&syntax);
    assert_eq!(landed.0, behind.0, "the same version");
    assert_ne!(landed, behind, "the parse that landed is told apart");

    let row = "function add(step: number) { return step; }\n";
    let text = row.repeat(language.parse_limit() / row.len() + 1);
    let buffer = fe_buffer::Buffer::new(&text);
    let mut syntax = fe_syntax::Syntax::new(language, buffer.current());
    syntax.finish(syntax.window_job(0..row.len() * 4).unwrap().run());
    let top = parse_of(&syntax);
    let far = text.len() / 2;
    syntax.finish(syntax.window_job(far..far + row.len() * 4).unwrap().run());
    assert_ne!(parse_of(&syntax), top, "another window");
}
