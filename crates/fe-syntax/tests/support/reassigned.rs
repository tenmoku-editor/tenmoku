//! Fixtures for reassigned variables and parameters: source text with every
//! name expected to be marked in `«` and `»`. The markers are taken out, the
//! text is parsed, and the marks found are put back in, to compare.

#![allow(dead_code)]

use fe_buffer::Buffer;
use fe_syntax::{Reassigned, Syntax, language_by_name, reassigned};

/// `text` parsed whole as `language`.
pub(crate) fn parsed(language: &str, text: &str) -> Syntax {
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(language_by_name(language).unwrap(), buffer.current());
    syntax.finish(syntax.parse_job().run());
    assert!(
        !syntax.tree().unwrap().root_node().has_error(),
        "the {language} fixture parses without errors"
    );
    syntax
}

/// The fixture without its markers.
pub(crate) fn source(fixture: &str) -> String {
    fixture.replace(['«', '»'], "")
}

/// What `language` finds in `fixture`'s text.
pub(crate) fn found(language: &str, fixture: &str) -> Vec<Reassigned> {
    reassigned(&parsed(language, &source(fixture))).unwrap()
}

/// `fixture`'s text with what `language` finds in markers.
pub(crate) fn marked(language: &str, fixture: &str) -> String {
    let text = source(fixture);
    let mut out = String::new();
    let mut at = 0;
    for it in found(language, fixture) {
        out.push_str(&text[at..it.range.start]);
        out.push('«');
        out.push_str(&text[it.range.clone()]);
        out.push('»');
        at = it.range.end;
    }
    out.push_str(&text[at..]);
    out
}

pub(crate) fn assert_marks(language: &str, fixture: &str) {
    assert_eq!(marked(language, fixture), fixture, "{language}");
}

/// The text of each mark that is a parameter's.
pub(crate) fn parameters(language: &str, fixture: &str) -> Vec<String> {
    let text = source(fixture);
    (found(language, fixture).into_iter())
        .filter(|it| it.parameter)
        .map(|it| text[it.range].to_owned())
        .collect()
}
