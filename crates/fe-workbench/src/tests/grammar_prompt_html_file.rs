//! The grammar offer for a `.html` file that is Go's `html/template`: it stays
//! HTML and is offered `gohtml`, whose install draws it; other pages are
//! offered nothing, and `files.associations`, a modeline and a language picked
//! for the file keep theirs. The JSON fixture stands in for the grammar.

use crate::GrammarOffer;

use super::grammar_prompt_pp_file::{
    click_install, file, install_button, language, offer, open, settle, toasts, window,
};

const GO: &str = "{{define \"x\"}}<p>{{.Name}}</p>{{end}}\n";

const VUE: &str = "<div v-if=\"ok\">{{ msg }}</div>\n";

fn gohtml() -> Vec<GrammarOffer> {
    vec![GrammarOffer {
        extensions: vec!["gohtml".into()],
        ..offer("gohtml", "Go HTML template")
    }]
}

#[gpui::test]
fn a_go_template_stays_html_until_the_offered_gohtml_is_installed(cx: &mut gpui::TestAppContext) {
    fe_syntax::unregister_language("gohtml");
    let (workbench, cx, dir) = window(gohtml(), cx);

    let vue = open(&workbench, &file(&dir, "vue.html", VUE), cx);
    assert_eq!(toasts(&workbench, cx), []);
    let go = open(&workbench, &file(&dir, "go.html", GO), cx);
    assert_eq!(language(&go, cx), "html");
    assert_eq!(
        install_button(&workbench, cx),
        "Install Go HTML template (1.0 MB)"
    );

    click_install(cx);
    settle(cx);

    let (now, other) = (language(&go, cx), language(&vue, cx));
    fe_syntax::unregister_language("gohtml");
    assert_eq!((now, other), ("gohtml", "html"));
}
