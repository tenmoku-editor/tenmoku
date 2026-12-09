//! JSX expansions: React's attribute names, void elements closed with
//! `/>`, and braces in text kept.

use fe_editor::snippet::Snippet;
use fe_emmet::{Error, Options, SelfClosing, Syntax, expand};

fn jsx(abbreviation: &str) -> String {
    expand(abbreviation, &Options::new(Syntax::Jsx))
        .unwrap_or_else(|e| panic!("{abbreviation}: {e}"))
        .snippet
}

#[test]
fn class_and_for_are_react_names() {
    assert_eq!(
        jsx("label.x[for=a]"),
        "<label htmlFor=\"a\" className=\"x\">${1}</label>${0}"
    );
    assert_eq!(jsx("div.a.b"), "<div className=\"a b\">${1}</div>${0}");
}

#[test]
fn void_elements_close_with_a_slash() {
    assert_eq!(jsx("br"), "<br />${0}");
    assert_eq!(jsx("img"), "<img src=\"${1}\" alt=\"${2}\" />${0}");
    assert_eq!(jsx("Foo/"), "<Foo />${0}");
    // Never `<br>text</br>`: a void element with content is refused.
    for abbreviation in ["br{text}", "img>span", "Foo/{x}"] {
        let result = expand(abbreviation, &Options::new(Syntax::Jsx));
        assert!(
            matches!(result, Err(Error::Invalid { .. })),
            "{abbreviation}: {result:?}"
        );
    }
    // HTML writes `<br>` unless asked for XHTML.
    let xhtml = Options {
        syntax: Syntax::Html,
        self_closing: SelfClosing::Xhtml,
    };
    assert_eq!(expand("br", &xhtml).unwrap().snippet, "<br />${0}");
    assert_eq!(
        expand("br", &Options::new(Syntax::Html)).unwrap().snippet,
        "<br>${0}"
    );
}

#[test]
fn braces_in_text_and_expressions_stay_literal() {
    let snippet = jsx("p{{count}}");
    assert_eq!(snippet, "<p>{count\\}</p>${0}");
    assert_eq!(Snippet::parse(&snippet).text(), "<p>{count}</p>");
    let handler = jsx("button[onClick={go}]");
    assert_eq!(handler, "<button onClick={go\\}>${1}</button>${0}");
    assert_eq!(
        Snippet::parse(&handler).text(),
        "<button onClick={go}></button>"
    );
}
