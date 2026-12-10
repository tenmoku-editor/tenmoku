//! Emmet's data, copied from emmetio/emmet at commit
//! `9f0944960ec3f14c994dfbe23a925e55858c7f43` (MIT License, Copyright (c)
//! 2020 Sergey Chikuyonok): `data/html.json` and `data/css.json` are its
//! `src/snippets/html.json` and `src/snippets/css.json` unchanged,
//! `data/lorem.txt` its `src/markup/lorem/latin.json` as text;
//! the inline-element, boolean-attribute and implicit-child lists and the
//! two variables are its `src/config.ts`, `src/snippets/variables.json` and
//! `src/markup/implicit-tag.ts` defaults. The HTML element and void-element
//! lists are ours, from the HTML standard.
//!
//! All three files are compiled in and parsed once.

use std::collections::HashMap;
use std::sync::OnceLock;

const HTML_JSON: &str = include_str!("../data/html.json");
const CSS_JSON: &str = include_str!("../data/css.json");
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

/// A CSS snippet: what a `css.json` key stands for.
pub(crate) struct CssEntry {
    /// The property it declares; empty for an at-rule snippet (`@media`),
    /// whose `default` is the whole text.
    pub(crate) property: String,
    /// What it expands to without a value, as snippet text: the table's
    /// single value (`${1:#fff}`, `url(${0})`) or its first keyword.
    pub(crate) default: Option<String>,
    /// The keywords a value may abbreviate (`d:f` is `flex`), in the
    /// table's order.
    pub(crate) keywords: Vec<String>,
}

impl CssEntry {
    /// `property` or `property:value|value`, as `css.json` writes it: one
    /// value is the default, several are keywords, the first of which is
    /// the default unless it is a snippet (`url(${0})|continue`).
    fn parse(text: &str) -> CssEntry {
        let (property, values) = text.split_once(':').unwrap_or((text, ""));
        let mut default = None;
        let mut keywords = Vec::new();
        let values: Vec<&str> = values.split('|').filter(|v| !v.is_empty()).collect();
        match values.as_slice() {
            [] => {}
            [only] => default = Some(only.to_string()),
            [first, rest @ ..] => {
                if first.contains('$') {
                    default = Some(first.to_string());
                } else {
                    keywords.push(first.to_string());
                    default = Some(format!("${{1:{first}}}"));
                }
                keywords.extend(
                    rest.iter()
                        .filter(|v| !v.contains('$'))
                        .map(|v| v.to_string()),
                );
            }
        }
        CssEntry {
            property: property.to_string(),
            default,
            keywords,
        }
    }
}

struct CssTable {
    entries: HashMap<String, CssEntry>,
    /// Every property the table declares, sorted, each with the keywords
    /// of its shortest key and no default.
    properties: Vec<CssEntry>,
}

fn css_table() -> &'static CssTable {
    static TABLE: OnceLock<CssTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let table: HashMap<String, String> =
            serde_json::from_str(CSS_JSON).expect("data/css.json is a JSON object of strings");
        let mut entries = HashMap::new();
        let mut properties: HashMap<String, (usize, &str, CssEntry)> = HashMap::new();
        for (keys, value) in &table {
            let entry = if keys.starts_with('@') {
                CssEntry {
                    property: String::new(),
                    default: Some(value.clone()),
                    keywords: Vec::new(),
                }
            } else {
                CssEntry::parse(value)
            };
            for key in keys.split('|') {
                if !entry.property.is_empty() {
                    let shorter =
                        |(len, k, _): &(usize, &str, CssEntry)| (key.len(), key) < (*len, *k);
                    let slot = properties.get(&entry.property);
                    if slot.is_none_or(shorter) {
                        let plain = CssEntry {
                            property: entry.property.clone(),
                            default: None,
                            keywords: entry.keywords.clone(),
                        };
                        properties.insert(entry.property.clone(), (key.len(), key, plain));
                    }
                }
                let copy = CssEntry {
                    property: entry.property.clone(),
                    default: entry.default.clone(),
                    keywords: entry.keywords.clone(),
                };
                entries.insert(key.to_string(), copy);
            }
        }
        let mut properties: Vec<CssEntry> = properties.into_values().map(|(_, _, e)| e).collect();
        properties.sort_by(|a, b| a.property.cmp(&b.property));
        CssTable {
            entries,
            properties,
        }
    })
}

/// The `css.json` entry for `key`; `css_entry("df")` is none, for it isn't
/// one: `d` with the keyword `f`.
pub(crate) fn css_entry(key: &str) -> Option<&'static CssEntry> {
    css_table().entries.get(key)
}

/// Every property `css.json` declares, sorted, with its keywords and no
/// default.
pub(crate) fn css_properties() -> &'static [CssEntry] {
    &css_table().properties
}
