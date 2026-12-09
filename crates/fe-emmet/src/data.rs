//! Emmet's data, copied from emmetio/emmet at commit
//! `9f0944960ec3f14c994dfbe23a925e55858c7f43` (MIT License, Copyright (c)
//! 2020 Sergey Chikuyonok): `data/html.json` is its `src/snippets/html.json`
//! unchanged, `data/lorem.txt` its `src/markup/lorem/latin.json` as text;
//! the inline-element, boolean-attribute and implicit-child lists and the
//! two variables are its `src/config.ts`, `src/snippets/variables.json` and
//! `src/markup/implicit-tag.ts` defaults. The HTML element and void-element
//! lists are ours, from the HTML standard.
//!
//! Both files are compiled in and parsed once.

use std::collections::HashMap;
use std::sync::OnceLock;

const HTML_JSON: &str = include_str!("../data/html.json");
const LOREM_TXT: &str = include_str!("../data/lorem.txt");

/// The markup snippet a name expands to (`"a"` gives `"a[href]"`), as an
/// abbreviation itself. `html.json` keys alias with `|`
/// (`"!|html:5"`).
pub(crate) fn snippet(name: &str) -> Option<&'static str> {
    static SNIPPETS: OnceLock<HashMap<String, String>> = OnceLock::new();
    SNIPPETS
        .get_or_init(|| {
            let table: HashMap<String, String> = serde_json::from_str(HTML_JSON)
                .expect("data/html.json is a JSON object of strings");
            let mut snippets = HashMap::new();
            for (keys, value) in table {
                for key in keys.split('|') {
                    snippets.insert(key.to_string(), value.clone());
                }
            }
            snippets
        })
        .get(name)
        .map(String::as_str)
}

/// The lorem ipsum vocabulary: the opening words, then the rest.
pub(crate) struct Vocabulary {
    pub(crate) common: Vec<&'static str>,
    pub(crate) words: Vec<&'static str>,
}

pub(crate) fn lorem() -> &'static Vocabulary {
    static VOCABULARY: OnceLock<Vocabulary> = OnceLock::new();
    VOCABULARY.get_or_init(|| {
        let mut lines = LOREM_TXT.lines().filter(|line| !line.starts_with('#'));
        let common = lines.next().unwrap_or("").split_whitespace().collect();
        let words = lines.flat_map(str::split_whitespace).collect();
        Vocabulary { common, words }
    })
}

/// `${lang}` and `${charset}`, the variables `html.json` uses; any other
/// stands for its name.
pub(crate) fn variable(name: &str) -> &str {
    match name {
        "lang" => "en",
        "locale" => "en-US",
        "charset" => "utf-8",
        other => other,
    }
}

/// Elements laid out inline: on their parent's row.
const INLINE: &[&str] = &[
    "a", "abbr", "acronym", "applet", "b", "basefont", "bdo", "big", "br", "button", "cite",
    "code", "del", "dfn", "em", "font", "i", "iframe", "img", "input", "ins", "kbd", "label",
    "map", "object", "q", "s", "samp", "select", "small", "span", "strike", "strong", "sub", "sup",
    "textarea", "tt", "u", "var",
];

pub(crate) fn is_inline(name: &str) -> bool {
    INLINE.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// Attributes whose value, if none is given, is their name
/// (`disabled="disabled"`).
const BOOLEAN_ATTRIBUTES: &[&str] = &[
    "contenteditable",
    "seamless",
    "async",
    "autofocus",
    "autoplay",
    "checked",
    "controls",
    "defer",
    "disabled",
    "formnovalidate",
    "hidden",
    "ismap",
    "loop",
    "multiple",
    "muted",
    "novalidate",
    "readonly",
    "required",
    "reversed",
    "selected",
    "typemustmatch",
];

pub(crate) fn is_boolean_attribute(name: &str) -> bool {
    BOOLEAN_ATTRIBUTES
        .iter()
        .any(|n| n.eq_ignore_ascii_case(name))
}

/// The element a nameless one (`.x`) is inside `parent`.
pub(crate) fn implicit_child(parent: &str) -> &'static str {
    match parent.to_ascii_lowercase().as_str() {
        "p" => "span",
        "ul" | "ol" => "li",
        "table" | "tbody" | "thead" | "tfoot" => "tr",
        "tr" => "td",
        "colgroup" => "col",
        "select" | "optgroup" => "option",
        "audio" | "video" => "source",
        "object" => "param",
        "map" => "area",
        other if is_inline(other) => "span",
        _ => "div",
    }
}

/// Void elements, which have no content or end tag.
const VOID: &[&str] = &[
    "area", "base", "basefont", "br", "col", "command", "embed", "frame", "hr", "img", "input",
    "isindex", "keygen", "link", "meta", "param", "source", "track", "wbr",
];

pub(crate) fn is_void(name: &str) -> bool {
    VOID.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// The HTML standard's elements, and SVG's and MathML's roots.
const ELEMENTS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "area",
    "article",
    "aside",
    "audio",
    "b",
    "base",
    "bdi",
    "bdo",
    "blockquote",
    "body",
    "br",
    "button",
    "canvas",
    "caption",
    "cite",
    "code",
    "col",
    "colgroup",
    "data",
    "datalist",
    "dd",
    "del",
    "details",
    "dfn",
    "dialog",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "i",
    "iframe",
    "img",
    "input",
    "ins",
    "kbd",
    "label",
    "legend",
    "li",
    "link",
    "main",
    "map",
    "mark",
    "math",
    "menu",
    "meta",
    "meter",
    "nav",
    "noscript",
    "object",
    "ol",
    "optgroup",
    "option",
    "output",
    "p",
    "param",
    "picture",
    "pre",
    "progress",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "script",
    "search",
    "section",
    "select",
    "slot",
    "small",
    "source",
    "span",
    "strong",
    "style",
    "sub",
    "summary",
    "sup",
    "svg",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "title",
    "tr",
    "track",
    "u",
    "ul",
    "var",
    "video",
    "wbr",
];

pub(crate) fn is_html_element(name: &str) -> bool {
    ELEMENTS.iter().any(|n| n.eq_ignore_ascii_case(name))
}
