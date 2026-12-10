//! Thymeleaf's attributes, values and elements colour apart in HTML.

#![cfg(all(feature = "html", feature = "javascript", feature = "css"))]

use fe_buffer::Buffer;
use fe_syntax::{Syntax, language_by_name};

const PAGE: &str = include_str!("fixtures/thymeleaf.html");

fn spans(text: &str) -> Vec<(std::ops::Range<usize>, &'static str)> {
    let mut syntax = Syntax::new(
        language_by_name("html").unwrap(),
        Buffer::new(text).current(),
    );
    syntax.finish(syntax.parse_job().run());
    loop {
        let spans = syntax.highlights(0..text.len());
        let missing = syntax.take_missing_languages();
        if missing.is_empty() {
            return spans
                .into_iter()
                .map(|span| (span.range, span.highlight.name()))
                .collect();
        }
        for name in missing {
            language_by_name(name);
        }
    }
}

/// The highlight of exactly `needle`, the first time it is found after
/// `context`.
fn highlight_of(context: &str, needle: &str) -> Option<&'static str> {
    let from = PAGE.find(context).expect(context);
    let start = from + PAGE[from..].find(needle).expect(needle);
    let range = start..start + needle.len();
    spans(PAGE)
        .into_iter()
        .find(|(r, _)| *r == range)
        .map(|(_, h)| h)
}

#[test]
fn thymeleaf_attributes_and_values() {
    for (name, value) in [
        ("xmlns:th", "http://www.thymeleaf.org"),
        ("th:text", "#{page.title}"),
        ("th:fragment", "list"),
        ("th:object", "${customer}"),
        ("th:utext", "*{greeting}"),
        ("data-th-text", "#{msg.key}"),
        ("th:each", "item : ${items}"),
        ("th:if", "${item.visible}"),
        ("th:href", "@{/orders/{id}(id=${o.id})}"),
        ("th:unless", "${items.empty}"),
        ("th:replace", "~{fragments/footer :: footer}"),
    ] {
        assert_eq!(highlight_of(name, name), Some("keyword"), "{name}");
        assert_eq!(highlight_of(name, value), Some("string.special"), "{value}");
    }
}

#[test]
fn thymeleaf_block_tags() {
    assert_eq!(highlight_of("<th:block", "th:block"), Some("keyword"));
    assert_eq!(highlight_of("</th:block", "th:block"), Some("keyword"));
    let self_closing = "<th:block/>";
    assert!(spans(self_closing).contains(&(1..9, "keyword")));
}

#[test]
fn ordinary_attributes_are_unchanged() {
    assert_eq!(highlight_of("class=", "class"), Some("attribute"));
    assert_eq!(highlight_of("class=", "orders"), Some("string"));
    assert_eq!(highlight_of(" href=", "href"), Some("attribute"));
    assert_eq!(highlight_of(" href=", "/orders"), Some("string"));
    assert_eq!(highlight_of("<div", "div"), Some("tag"));
}

#[test]
fn script_and_style_stay_javascript_and_css() {
    assert_eq!(highlight_of("<script>", "const"), Some("keyword"));
    assert_eq!(highlight_of("<script>", "42"), Some("number"));
    assert_eq!(highlight_of("<style>", "color"), Some("property"));
}

#[test]
fn inline_expressions_are_plain_text() {
    let start = PAGE.find("Total: [[${x}]]").unwrap();
    let end = start + "Total: [[${x}]]".len();
    let touching: Vec<_> = spans(PAGE)
        .into_iter()
        .filter(|(r, _)| r.start < end && r.end > start)
        .collect();
    assert!(touching.is_empty(), "{touching:?}");
}
