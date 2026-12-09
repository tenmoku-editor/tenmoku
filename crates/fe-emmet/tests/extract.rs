//! Finding the abbreviation before the caret, and telling a bare word
//! worth expanding.

use fe_emmet::{Extracted, Syntax, extract, is_known};

fn found(before_caret: &str) -> Option<(usize, String)> {
    extract(before_caret, Syntax::Html).map(
        |Extracted {
             start,
             abbreviation,
         }| (start, abbreviation),
    )
}

#[test]
fn it_starts_after_text() {
    assert_eq!(found("hello ul>li"), Some((6, "ul>li".to_string())));
    assert_eq!(found("\tdiv.x"), Some((1, "div.x".to_string())));
}

#[test]
fn it_starts_after_a_tag() {
    assert_eq!(found("<div>ul>li"), Some((5, "ul>li".to_string())));
    assert_eq!(found("<a href=\"x\">span"), Some((12, "span".to_string())));
    assert_eq!(found("</p>em"), Some((4, "em".to_string())));
}

#[test]
fn brackets_keep_what_is_inside() {
    assert_eq!(
        found("a[title=\"x y\"]"),
        Some((0, "a[title=\"x y\"]".to_string()))
    );
    assert_eq!(
        found("say p{hello there}"),
        Some((4, "p{hello there}".to_string()))
    );
    assert_eq!(found("x (a>b)+c"), Some((2, "(a>b)+c".to_string())));
    // Unbalanced: `]` with no `[`.
    assert_eq!(found("a title=x]"), None);
}

#[test]
fn quotes_and_escapes_hide_brackets() {
    assert_eq!(
        found("a[title=\"x y]\"]"),
        Some((0, "a[title=\"x y]\"]".to_string()))
    );
    assert_eq!(
        found("a[title=\"(\"]"),
        Some((0, "a[title=\"(\"]".to_string()))
    );
    assert_eq!(found("a[title='[']"), Some((0, "a[title='[']".to_string())));
    assert_eq!(found("p{a\\}b}"), Some((0, "p{a\\}b}".to_string())));
    assert_eq!(found("say p{it's}"), Some((4, "p{it's}".to_string())));
    // An apostrophe in a bare value isn't a quote.
    assert_eq!(
        found("p[title=it's]"),
        Some((0, "p[title=it's]".to_string()))
    );
    assert_eq!(
        found("x p[a=it's b=\"c d\"]"),
        Some((2, "p[a=it's b=\"c d\"]".to_string()))
    );
    assert_eq!(found("x div\\ y"), Some((2, "div\\ y".to_string())));
}

#[test]
fn an_unfinished_bracket_is_nothing() {
    assert_eq!(found("div[title"), None);
    assert_eq!(found("p{hello"), None);
    assert_eq!(found("a(b]"), None);
    assert_eq!(found("a[b)"), None);
    assert_eq!(found("a[title=\"x]"), None);
    // A `(` closing nothing is text before it, as in JSX.
    assert_eq!(found("return (ul>li"), Some((8, "ul>li".to_string())));
}

#[test]
fn tags_with_underscores_and_dots_end_too() {
    assert_eq!(found("<my_tag>div"), Some((8, "div".to_string())));
    assert_eq!(found("<Foo.Bar>div"), Some((9, "div".to_string())));
    assert_eq!(
        found("<a data-x=\"1\" hidden>em"),
        Some((21, "em".to_string()))
    );
}

#[test]
fn nothing_to_find() {
    assert_eq!(found(""), None);
    assert_eq!(found("foo "), None);
    assert_eq!(found("<div>"), None);
    // Leading operators are dropped.
    assert_eq!(found("+ul"), Some((1, "ul".to_string())));
}

#[test]
fn known_words() {
    assert!(is_known("div", Syntax::Html));
    assert!(is_known("ul", Syntax::Jsx));
    assert!(is_known("a:link", Syntax::Html));
    assert!(is_known("!", Syntax::Html));
    assert!(is_known("lorem10", Syntax::Html));
    assert!(!is_known("foo", Syntax::Html));
    assert!(!is_known("div", Syntax::Css));
}
