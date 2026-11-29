//! C# `Regex.*` / `new Regex(..)` and Java `Pattern.compile` / `String.matches`
//! strings are highlighted by the hidden regex grammar: verbatim and raw strings
//! whole, escaped strings and Java text blocks only when their content has no
//! backslash.

#![cfg(all(feature = "regex", feature = "csharp", feature = "java"))]

use fe_buffer::Buffer;
use fe_syntax::{HighlightSpan, Syntax, language_by_name};

/// `text` parsed and highlighted, with every layer it asks for loaded.
fn highlighted(language: &str, text: &str) -> (Syntax, Vec<HighlightSpan>) {
    let mut syntax = Syntax::new(
        language_by_name(language).unwrap(),
        Buffer::new(text).current(),
    );
    syntax.finish(syntax.parse_job().run());
    loop {
        let spans = syntax.highlights(0..text.len());
        let missing = syntax.take_missing_languages();
        if missing.is_empty() {
            return (syntax, spans);
        }
        for name in missing {
            language_by_name(name);
        }
    }
}

fn named(text: &str, spans: Vec<HighlightSpan>) -> Vec<(String, &'static str)> {
    spans
        .into_iter()
        .map(|span| (text[span.range].to_string(), span.highlight.name()))
        .collect()
}

fn spans(language: &str, text: &str) -> Vec<(String, &'static str)> {
    named(text, highlighted(language, text).1)
}

/// The language and text of each injected layer of `text`.
fn layers<'a>(syntax: &Syntax, text: &'a str) -> Vec<(&'static str, &'a str)> {
    // A layer's root is the one node of it without a parent.
    syntax
        .injected_nodes(0..text.len())
        .into_iter()
        .filter(|node| node.parent.is_none())
        .map(|node| (node.language, &text[node.range]))
        .collect()
}

fn has(found: &[(String, &str)], text: &str, highlight: &str) -> bool {
    found.iter().any(|(t, h)| t == text && *h == highlight)
}

#[test]
fn csharp_verbatim_regex_is_injected() {
    let found = spans(
        "csharp",
        "class C { bool f(string s) => Regex.IsMatch(s, @\"\\d+\"); }\n",
    );
    assert!(has(&found, "\\d", "escape"), "{found:?}");
    assert!(has(&found, "+", "operator"), "{found:?}");
}

#[test]
fn csharp_new_regex_is_injected() {
    let found = spans(
        "csharp",
        "class C { Regex r = new Regex(@\"\\d+\", RegexOptions.None); Regex q = new Regex(\"a+b\"); }\n",
    );
    assert!(has(&found, "\\d", "escape"), "{found:?}");
    assert!(has(&found, "+", "operator"), "{found:?}");
    let raw = spans(
        "csharp",
        "class C { Regex r = new Regex(\"\"\"\\d+\"\"\"); }\n",
    );
    assert!(has(&raw, "\\d", "escape"), "{raw:?}");
}

#[test]
fn csharp_escaped_string_with_backslash_stays_a_string() {
    let found = spans(
        "csharp",
        "class C { bool f(string s) => Regex.IsMatch(s, \"a\\\\d+\"); }\n",
    );
    assert!(!has(&found, "+", "operator"), "{found:?}");
    assert!(!has(&found, "\\d", "escape"), "{found:?}");
}

#[test]
fn java_pattern_compile_without_backslash_is_injected() {
    let found = spans(
        "java",
        "class C { Pattern p = Pattern.compile(\"a+b\"); boolean m = s.matches(\"x*\"); }\n",
    );
    assert!(has(&found, "+", "operator"), "{found:?}");
    assert!(has(&found, "*", "operator"), "{found:?}");
}

#[test]
fn java_escaped_backslash_string_stays_a_string() {
    let found = spans(
        "java",
        "class C { Pattern p = Pattern.compile(\"\\\\d+\"); }\n",
    );
    assert!(!has(&found, "+", "operator"), "{found:?}");
    assert!(!has(&found, "\\\\d", "escape"), "{found:?}");
}

#[test]
fn java_escaped_text_block_stays_a_string() {
    // The escape splits the content, leaving pieces without a backslash on
    // either side of it, or before it only, or after it only.
    for content in ["x*\\\\d+", "x*\n\\t", "\\\\d+", "a+\"b\\\"c*"] {
        for call in ["Pattern.compile", "s.matches", "Pattern.matches"] {
            let text = format!("class C {{ Object p = {call}(\"\"\"\n{content}\"\"\"); }}\n");
            let (syntax, spans) = highlighted("java", &text);
            assert_eq!(layers(&syntax, &text), [], "{text}");
            let found = named(&text, spans);
            assert!(!has(&found, "+", "operator"), "{text}: {found:?}");
            assert!(!has(&found, "*", "operator"), "{text}: {found:?}");
        }
    }
}

#[test]
fn java_text_block_with_quotes_is_one_regex() {
    // The grammar cuts the content at each quote: the group opens in one
    // piece and closes in another.
    let content = "\n(a|\n\"b\" // [\"c]\n)+\n";
    for call in ["Pattern.compile", "s.split", "Pattern.matches"] {
        let text = format!("class C {{ Object p = {call}(\"\"\"{content}\"\"\"); }}\n");
        let (syntax, spans) = highlighted("java", &text);
        // The layer's tree starts past the block's opening line break.
        assert_eq!(layers(&syntax, &text), [("regex", &content[1..])], "{text}");
        let nodes = syntax.injected_nodes(0..text.len());
        let group = nodes
            .iter()
            .find(|node| node.kind == "anonymous_capturing_group")
            .unwrap_or_else(|| panic!("no group: {nodes:?}"));
        assert_eq!(&text[group.range.clone()], "(a|\n\"b\" // [\"c]\n)");
        assert!(nodes.iter().all(|node| node.kind != "ERROR"), "{nodes:?}");
        let found = named(&text, spans);
        assert!(has(&found, "+", "operator"), "{text}: {found:?}");
    }
}

/// Only the last line is highlighted, past the piece that the pattern matches.
#[test]
fn java_text_block_is_injected_from_a_later_line() {
    let text = "class C { Object p = Pattern.compile(\"\"\"\n(\n\"a\"\nb)+\"\"\"); }\n";
    // Compile the regex query first, so the one highlight below finds it.
    highlighted("java", text);
    let mut syntax = Syntax::new(
        language_by_name("java").unwrap(),
        Buffer::new(text).current(),
    );
    syntax.finish(syntax.parse_job().run());
    let start = text.find("b)+").unwrap();
    let found = named(text, syntax.highlights(start..start + 3));
    assert!(has(&found, "+", "operator"), "{found:?}");
}

#[test]
fn other_calls_are_not_injected() {
    let cs = spans(
        "csharp",
        "class C { void f() { Other.IsMatch(s, @\"\\d+\"); Regex.Escape(@\"\\d+\"); new Other(@\"\\d+\"); } }\n",
    );
    assert!(!has(&cs, "+", "operator"), "{cs:?}");
    let java = spans(
        "java",
        "class C { void f() { Pattern.quote(\"a+b\"); foo.compile(\"a+b\"); s.contains(\"a+b\"); } }\n",
    );
    assert!(!has(&java, "+", "operator"), "{java:?}");
}
