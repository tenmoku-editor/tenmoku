//! The grammar offer for a `.m` file, which Objective-C and MATLAB both claim:
//! its content decides. MATLAB content, with Objective-C installed but not
//! MATLAB, is drawn plain and offered MATLAB, and the reverse; once the offered
//! grammar registers the open file is drawn as it, unless its language was
//! chosen by hand. Content that could be either is offered nothing while one
//! of the two is installed, and Objective-C while neither is. A modeline or
//! `files.associations` that gives the file a language, registered or still
//! on its way, means no offer at all. The JSON fixture stands in for both
//! grammars; the text is each one's sample.

use std::{fs, path::Path, rc::Rc, time::Duration};

use gpui::{App, AppContext as _, Entity, Task, VisualTestContext};

use super::{draw, language, open, reload, settings};
use crate::{GrammarOffer, GrammarOffers, PROMPT_FILE, Workbench};

fn offer(language: &str, name: &str) -> GrammarOffer {
    GrammarOffer {
        language: language.into(),
        name: name.into(),
        extensions: vec!["m".into()],
        file_names: Vec::new(),
        shebangs: Vec::new(),
        packs: Vec::new(),
        size: 1_000_000,
        sha256: "ab".repeat(32),
    }
}

/// The fixture grammar as `language`, claiming `.m`.
fn spec(language: &str) -> fe_syntax::GrammarSpec {
    fe_syntax::set_grammar_deadlines(fe_syntax::GrammarDeadlines {
        load: Duration::from_secs(120),
        parse: Duration::from_secs(120),
    });
    fe_syntax::GrammarSpec {
        language: language.into(),
        wasm: Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fe-syntax/tests/fixtures/tree-sitter-json.wasm"),
        extensions: vec!["m".into()],
        ..fe_syntax::GrammarSpec::default()
    }
}

/// Withdraws both, then registers `languages`, in order.
fn registered(languages: &[&str]) {
    for language in ["objc", "matlab"] {
        fe_syntax::unregister_language(language);
    }
    for language in languages {
        fe_syntax::register_language(&spec(language)).expect("the fixture registers");
    }
}

/// An installed extension's language that hasn't registered yet.
const PENDING: &str = "mpending";

fn is_registered(language: &str) -> bool {
    fe_syntax::language_names().any(|name| name == language)
}

/// `extensions/grammars/<language>/test/sample.m`.
fn sample(language: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../extensions/grammars")
        .join(language)
        .join("test/sample.m");
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Offers both, released, installed when registered, as [`PENDING`] is
/// too; an install registers the fixture as the language installed.
fn offers(state: &Path, cx: &mut VisualTestContext) {
    let offers = GrammarOffers {
        catalog: vec![offer("objc", "Objective-C"), offer("matlab", "MATLAB")],
        packs: Vec::new(),
        detect: None,
        installed: Rc::new(|language: &str| language == PENDING || is_registered(language)),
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
fn toasts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<(String, Vec<String>)> {
    workbench.read_with(cx, |workbench, cx| workbench.grammar_prompt_toasts(cx))
}

/// The one offer's first button: Install.
fn install_button(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    let toasts = toasts(workbench, cx);
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    toasts[0].1.first().cloned().expect("an offer has buttons")
}

/// A workbench on a folder, offering both, and the folder.
fn window(
    cx: &mut gpui::TestAppContext,
) -> (Entity<Workbench>, &mut VisualTestContext, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("state")).unwrap();
    let (workbench, cx) = super::open_root(cx, dir.path());
    offers(&dir.path().join("state"), cx);
    (workbench, cx, dir)
}

fn file(dir: &tempfile::TempDir, name: &str, text: &str) -> std::path::PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, text).unwrap();
    path
}

/// Far enough for an installed language to be seen to have registered.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..12 {
        cx.executor().advance_clock(Duration::from_millis(250));
        draw(cx);
    }
}

#[gpui::test]
fn a_matlab_m_file_offers_matlab_while_only_objc_is_installed(cx: &mut gpui::TestAppContext) {
    registered(&["objc"]);
    let (workbench, cx, dir) = window(cx);

    let editor = open(&workbench, &file(&dir, "a.m", &sample("matlab")), cx);

    assert_eq!(language(&editor, cx), "");
    let toasts = toasts(&workbench, cx);
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert_eq!(
        toasts[0].0,
        "Syntax highlighting for MATLAB isn't installed"
    );
    assert_eq!(
        toasts[0].1,
        ["Install MATLAB (1.0 MB)", "Not now", "Don't ask for MATLAB"]
    );
}

#[gpui::test]
fn objc_content_with_only_matlab_installed_is_plain_and_offered_objc(
    cx: &mut gpui::TestAppContext,
) {
    registered(&["matlab"]);
    let (workbench, cx, dir) = window(cx);

    let editor = open(&workbench, &file(&dir, "a.m", &sample("objc")), cx);

    assert_eq!(language(&editor, cx), "");
    assert_eq!(
        install_button(&workbench, cx),
        "Install Objective-C (1.0 MB)"
    );
}

/// Content that could be either, opened with `installed` the one installed:
/// its language, and no offer.
fn unsure_with(installed: &str, cx: &mut gpui::TestAppContext) {
    registered(&[installed]);
    let (workbench, cx, dir) = window(cx);
    let editor = open(&workbench, &file(&dir, "a.m", "x = 1;\ny = 2;\n"), cx);
    let now = language(&editor, cx);
    registered(&[]);
    assert_eq!(now, installed);
    assert_eq!(toasts(&workbench, cx), []);
}

#[gpui::test]
fn unsure_content_is_offered_nothing_while_objc_is_installed(cx: &mut gpui::TestAppContext) {
    unsure_with("objc", cx);
}

#[gpui::test]
fn unsure_content_is_offered_nothing_while_matlab_is_installed(cx: &mut gpui::TestAppContext) {
    unsure_with("matlab", cx);
}

#[gpui::test]
fn unsure_content_is_offered_objc_while_neither_is_installed(cx: &mut gpui::TestAppContext) {
    registered(&[]);
    let (workbench, cx, dir) = window(cx);

    let editor = open(&workbench, &file(&dir, "a.m", "x = 1;\ny = 2;\n"), cx);

    assert_eq!(language(&editor, cx), "");
    assert_eq!(
        install_button(&workbench, cx),
        "Install Objective-C (1.0 MB)"
    );
}

/// Clicks the one offer's Install.
fn click_install(cx: &mut VisualTestContext) {
    let install = cx.debug_bounds("toast-choice-0-0").expect("Install");
    cx.simulate_click(install.center(), gpui::Modifiers::none());
    draw(cx);
}

#[gpui::test]
fn the_installed_language_draws_the_open_file_but_not_one_chosen_by_hand(
    cx: &mut gpui::TestAppContext,
) {
    registered(&["objc"]);
    let (workbench, cx, dir) = window(cx);
    let chosen = open(&workbench, &file(&dir, "b.m", &sample("matlab")), cx);
    chosen.update(cx, |view, cx| view.set_language(None, cx));
    let editor = open(&workbench, &file(&dir, "a.m", &sample("matlab")), cx);
    assert_eq!(language(&editor, cx), "");

    click_install(cx);
    settle(cx);

    let (now, kept) = (language(&editor, cx), language(&chosen, cx));
    registered(&[]);
    assert_eq!(now, "matlab", "objc is installed too");
    assert_eq!(kept, "", "chosen by hand");
}

#[gpui::test]
fn the_installed_objc_draws_the_open_file_while_matlab_is_installed(cx: &mut gpui::TestAppContext) {
    registered(&["matlab"]);
    let (workbench, cx, dir) = window(cx);
    let editor = open(&workbench, &file(&dir, "a.m", &sample("objc")), cx);
    assert_eq!(language(&editor, cx), "");

    click_install(cx);
    settle(cx);

    let now = language(&editor, cx);
    registered(&[]);
    assert_eq!(now, "objc");
}

#[gpui::test]
fn a_modeline_naming_the_installed_language_beats_the_content(cx: &mut gpui::TestAppContext) {
    registered(&["objc"]);
    let (workbench, cx, dir) = window(cx);
    let text = format!("{}% vim: set ft=objc:\n", sample("matlab"));

    let editor = open(&workbench, &file(&dir, "a.m", &text), cx);

    let (now, offered) = (language(&editor, cx), toasts(&workbench, cx));
    registered(&[]);
    assert_eq!(now, "objc");
    assert_eq!(offered, []);
}

#[gpui::test]
fn an_association_naming_the_installed_language_beats_the_content(cx: &mut gpui::TestAppContext) {
    registered(&["matlab"]);
    let (workbench, cx, dir) = window(cx);
    let associated = settings(&[("*.m", "matlab")], &[]);
    reload(&workbench, &fe_config::Settings::default(), &associated, cx);

    let editor = open(&workbench, &file(&dir, "a.m", &sample("objc")), cx);

    let (now, offered) = (language(&editor, cx), toasts(&workbench, cx));
    registered(&[]);
    assert_eq!(now, "matlab");
    assert_eq!(offered, []);
}

/// A modeline naming a language that doesn't claim `.m`, with neither of the
/// two installed: neither is offered.
#[gpui::test]
fn a_modeline_naming_another_language_is_offered_nothing(cx: &mut gpui::TestAppContext) {
    registered(&[]);
    let (workbench, cx, dir) = window(cx);
    let text = format!("{}% vim: set ft=json:\n", sample("matlab"));

    let editor = open(&workbench, &file(&dir, "a.m", &text), cx);

    assert_eq!(language(&editor, cx), "json");
    assert_eq!(toasts(&workbench, cx), []);
}

/// An association naming a language that doesn't claim `.m`, with neither of
/// the two installed: neither is offered, whatever the content says.
#[gpui::test]
fn an_association_naming_another_language_is_offered_nothing(cx: &mut gpui::TestAppContext) {
    registered(&[]);
    let (workbench, cx, dir) = window(cx);
    let associated = settings(&[("*.m", "json")], &[]);
    reload(&workbench, &fe_config::Settings::default(), &associated, cx);

    let matlab = open(&workbench, &file(&dir, "a.m", &sample("matlab")), cx);
    let unsure = open(&workbench, &file(&dir, "b.m", "x = 1;\n"), cx);

    assert_eq!(language(&matlab, cx), "json");
    assert_eq!(language(&unsure, cx), "json");
    assert_eq!(toasts(&workbench, cx), []);
}

/// An association naming a language still on its way, for a file whose
/// shebang gives it another without the association: nothing is offered,
/// and the file is drawn as the associated language once it registers.
#[gpui::test]
fn an_association_to_a_language_on_its_way_is_offered_nothing(cx: &mut gpui::TestAppContext) {
    registered(&[]);
    fe_syntax::unregister_language(PENDING);
    let (workbench, cx, dir) = window(cx);
    let associated = settings(&[("*.m", PENDING)], &[]);
    reload(&workbench, &fe_config::Settings::default(), &associated, cx);
    let text = "#!/usr/bin/env python\nx = 1\n";
    assert_eq!(
        fe_syntax::detect_language(Some(Path::new("a.m")), text, ""),
        Some("python"),
        "detection without the association gives one"
    );

    let editor = open(&workbench, &file(&dir, "a.m", text), cx);
    let offered = toasts(&workbench, cx);

    let mut later = spec(PENDING);
    later.extensions.clear();
    fe_syntax::register_language(&later).expect("the fixture registers");
    settle(cx);
    let now = language(&editor, cx);
    let after = toasts(&workbench, cx);
    fe_syntax::unregister_language(PENDING);
    assert_eq!(offered, []);
    assert_eq!(now, PENDING);
    assert_eq!(after, []);
}
