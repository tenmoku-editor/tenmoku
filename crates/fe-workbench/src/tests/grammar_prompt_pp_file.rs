//! The grammar offer for a `.pp` file, which Pascal and Puppet both claim:
//! its content decides, and Puppet is offered only for a file that looks like
//! Puppet. With both in the catalog and neither installed, Puppet content is
//! offered Puppet, Pascal content Pascal, and content that could be either
//! Pascal; with only Puppet in the catalog, Pascal-looking and unsure files
//! are offered nothing. Once the offered Puppet registers, the open
//! Puppet-looking file is drawn as it and a Pascal-looking one isn't. The JSON
//! fixture stands in for both grammars.
//!
//! The helpers are `file_associations_redetect::grammar_prompt_m_file`'s,
//! with the catalog a parameter.

use std::{fs, path::Path, rc::Rc, time::Duration};

use fe_gpui::EditorView;
use gpui::{App, AppContext as _, Entity, Task, VisualTestContext};

use crate::{GrammarOffer, GrammarOffers, PROMPT_FILE, Workbench};

const PASCAL: &str = "program Hello;\nbegin\n  WriteLn('Hello');\nend.\n";

const UNSURE: &str = "foo\n";

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Opens `path` in the active pane: its editor.
pub(super) fn open(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    pane.read_with(cx, |pane, _| pane.active_editor().cloned())
        .expect("an editor")
}

/// The editor's language, `""` for plain text.
pub(super) fn language(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> &'static str {
    editor.read_with(cx, |editor, _| {
        editor
            .syntax()
            .map_or("", |syntax| syntax.language().name())
    })
}

pub(super) fn offer(language: &str, name: &str) -> GrammarOffer {
    GrammarOffer {
        language: language.into(),
        name: name.into(),
        extensions: vec!["pp".into()],
        file_names: Vec::new(),
        shebangs: Vec::new(),
        packs: Vec::new(),
        size: 1_000_000,
        sha256: "ab".repeat(32),
    }
}

/// The fixture grammar as `language`, claiming `.pp`.
fn spec(language: &str) -> fe_syntax::GrammarSpec {
    fe_syntax::set_grammar_deadlines(fe_syntax::GrammarDeadlines {
        load: Duration::from_secs(120),
        parse: Duration::from_secs(120),
    });
    fe_syntax::GrammarSpec {
        language: language.into(),
        wasm: Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fe-syntax/tests/fixtures/tree-sitter-json.wasm"),
        extensions: vec!["pp".into()],
        ..fe_syntax::GrammarSpec::default()
    }
}

/// Withdraws both.
fn unregistered() {
    for language in ["puppet", "pascal"] {
        fe_syntax::unregister_language(language);
    }
}

fn is_registered(language: &str) -> bool {
    fe_syntax::language_names().any(|name| name == language)
}

/// `extensions/grammars/puppet/test/sample.pp`.
fn puppet() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../extensions/grammars/puppet/test/sample.pp");
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Offers `catalog`, released, installed when registered; an install
/// registers the fixture as the language installed.
fn offers(state: &Path, catalog: Vec<GrammarOffer>, cx: &mut VisualTestContext) {
    let offers = GrammarOffers {
        catalog,
        packs: Vec::new(),
        detect: None,
        installed: Rc::new(is_registered),
        fetch: Rc::new(|_, _| Task::ready(Ok(Vec::new()))),
        install: Rc::new(|offer: &GrammarOffer, _, cx: &mut App| {
            let spec = spec(&offer.language);
            cx.background_spawn(async move {
                fe_syntax::register_language(&spec).expect("the fixture registers");
                Ok(())
            })
        }),
        never_file: Some(state.join(PROMPT_FILE)),
    };
    cx.update(|_, cx| crate::set_grammar_offers(cx, offers));
    draw(cx);
}

/// The open notifications' titles and buttons.
pub(super) fn toasts(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Vec<(String, Vec<String>)> {
    workbench.read_with(cx, |workbench, cx| workbench.grammar_prompt_toasts(cx))
}

/// The one offer's first button: Install.
pub(super) fn install_button(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    let toasts = toasts(workbench, cx);
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    toasts[0].1.first().cloned().expect("an offer has buttons")
}

/// A workbench on a folder, offering `catalog`, and the folder.
pub(super) fn window(
    catalog: Vec<GrammarOffer>,
    cx: &mut gpui::TestAppContext,
) -> (Entity<Workbench>, &mut VisualTestContext, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("state")).unwrap();
    let (workbench, cx) = super::open_root(cx, dir.path());
    offers(&dir.path().join("state"), catalog, cx);
    (workbench, cx, dir)
}

/// Both, Puppet first, so that catalog order doesn't pick it.
fn both() -> Vec<GrammarOffer> {
    vec![offer("puppet", "Puppet"), offer("pascal", "Pascal")]
}

pub(super) fn file(dir: &tempfile::TempDir, name: &str, text: &str) -> std::path::PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, text).unwrap();
    path
}

/// Far enough for an installed language to be seen to have registered.
pub(super) fn settle(cx: &mut VisualTestContext) {
    for _ in 0..12 {
        cx.executor().advance_clock(Duration::from_millis(250));
        draw(cx);
    }
}

/// Opens `a.pp` holding `text` with both in the catalog and neither
/// installed: its Install button.
fn offered_for(text: &str, cx: &mut gpui::TestAppContext) -> String {
    unregistered();
    let (workbench, cx, dir) = window(both(), cx);
    let editor = open(&workbench, &file(&dir, "a.pp", text), cx);
    assert_eq!(language(&editor, cx), "");
    install_button(&workbench, cx)
}

#[gpui::test]
fn puppet_content_is_offered_puppet(cx: &mut gpui::TestAppContext) {
    assert_eq!(offered_for(&puppet(), cx), "Install Puppet (1.0 MB)");
}

#[gpui::test]
fn pascal_content_is_offered_pascal(cx: &mut gpui::TestAppContext) {
    assert_eq!(offered_for(PASCAL, cx), "Install Pascal (1.0 MB)");
}

#[gpui::test]
fn unsure_content_is_offered_pascal_never_puppet(cx: &mut gpui::TestAppContext) {
    assert_eq!(offered_for(UNSURE, cx), "Install Pascal (1.0 MB)");
}

/// Puppet in Pascal's comments, a line comment and one opened after code,
/// is no Puppet signal.
#[gpui::test]
fn pascal_with_puppet_in_its_comments_is_offered_pascal(cx: &mut gpui::TestAppContext) {
    let text = format!("// Collects User <| |>.\nWriteLn('hi'); (*\ninclude foo\n*)\n{PASCAL}");
    assert_eq!(offered_for(&text, cx), "Install Pascal (1.0 MB)");
}

#[gpui::test]
fn with_only_puppet_in_the_catalog_other_content_is_offered_nothing(cx: &mut gpui::TestAppContext) {
    unregistered();
    let (workbench, cx, dir) = window(vec![offer("puppet", "Puppet")], cx);

    let pascal = open(&workbench, &file(&dir, "a.pp", PASCAL), cx);
    let unsure = open(&workbench, &file(&dir, "b.pp", UNSURE), cx);

    assert_eq!((language(&pascal, cx), language(&unsure, cx)), ("", ""));
    assert_eq!(toasts(&workbench, cx), []);
}

/// Clicks the one offer's Install.
pub(super) fn click_install(cx: &mut VisualTestContext) {
    let install = cx.debug_bounds("toast-choice-0-0").expect("Install");
    cx.simulate_click(install.center(), gpui::Modifiers::none());
    draw(cx);
}

#[gpui::test]
fn the_installed_puppet_draws_the_puppet_file_but_not_the_pascal_one(
    cx: &mut gpui::TestAppContext,
) {
    unregistered();
    let (workbench, cx, dir) = window(vec![offer("puppet", "Puppet")], cx);
    let pascal = open(&workbench, &file(&dir, "b.pp", PASCAL), cx);
    let editor = open(&workbench, &file(&dir, "a.pp", &puppet()), cx);
    assert_eq!(language(&editor, cx), "");
    assert_eq!(install_button(&workbench, cx), "Install Puppet (1.0 MB)");

    click_install(cx);
    settle(cx);

    let (now, other) = (language(&editor, cx), language(&pascal, cx));
    unregistered();
    assert_eq!(now, "puppet");
    assert_eq!(other, "", "Pascal-looking");
}
