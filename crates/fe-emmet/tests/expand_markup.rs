//! HTML expansions: each one's snippet text, and its tabstops as the
//! editor's snippet parser reads them, in document order with `$0` last.

use fe_editor::snippet::{Snippet, StopId};
use fe_emmet::{Error, Options, Syntax, expand, wrap};

fn html(abbreviation: &str) -> String {
    expand(abbreviation, &Options::new(Syntax::Html))
        .unwrap_or_else(|e| panic!("{abbreviation}: {e}"))
        .snippet
}

/// Checks `snippet` parses to `text` with one stop per entry of `stops`
/// (its placeholder text), visited in document order, then `$0` at `end`
/// (a byte offset in `text`).
fn assert_stops(snippet: &str, text: &str, stops: &[&str], end: usize) {
    let parsed = Snippet::parse(snippet);
    assert_eq!(parsed.text(), text, "{snippet}");
    let tabstops = parsed.tabstops();
    assert_eq!(tabstops.len(), stops.len() + 1, "{snippet}: {tabstops:?}");
    let mut previous = 0;
    for (i, (stop, placeholder)) in tabstops.iter().zip(stops).enumerate() {
        assert_eq!(stop.id, StopId::Number(i as u32 + 1), "{snippet}");
        let range = stop.ranges[0].clone();
        assert!(
            range.start >= previous,
            "{snippet}: stop {} out of order",
            i + 1
        );
        previous = range.start;
        assert_eq!(&text[range], *placeholder, "{snippet}: stop {}", i + 1);
    }
    let last = tabstops.last().unwrap();
    assert_eq!(last.id, StopId::Number(0), "{snippet}");
    assert_eq!(last.ranges[0], end..end, "{snippet}");
    assert!(end >= previous, "{snippet}: $0 before the other stops");
}

#[test]
fn a_list_repeats_its_items_each_with_a_stop() {
    let snippet = html("ul>li.item*3");
    assert_eq!(
        snippet,
        "<ul>\n\t<li class=\"item\">${1}</li>\n\t<li class=\"item\">${2}</li>\n\t<li class=\"item\">${3}</li>\n</ul>${0}"
    );
    let text = "<ul>\n\t<li class=\"item\"></li>\n\t<li class=\"item\"></li>\n\t<li class=\"item\"></li>\n</ul>";
    assert_stops(&snippet, text, &["", "", ""], text.len());
    let first = Snippet::parse(&snippet).tabstops()[0].ranges[0].start;
    assert_eq!(first, text.find("</li>").unwrap());
}

#[test]
fn id_and_class_become_attributes() {
    let snippet = html("div#main.wrap");
    assert_eq!(snippet, "<div id=\"main\" class=\"wrap\">${1}</div>${0}");
    let text = "<div id=\"main\" class=\"wrap\"></div>";
    assert_stops(&snippet, text, &[""], text.len());
}

#[test]
fn text_fills_the_element() {
    let snippet = html("p{text}");
    assert_eq!(snippet, "<p>text</p>${0}");
    assert_stops(&snippet, "<p>text</p>", &[], "<p>text</p>".len());
}

#[test]
fn a_group_and_a_sibling() {
    let snippet = html("(header>nav)+main");
    assert_eq!(
        snippet,
        "<header>\n\t<nav>${1}</nav>\n</header>\n<main>${2}</main>${0}"
    );
    let text = "<header>\n\t<nav></nav>\n</header>\n<main></main>";
    assert_stops(&snippet, text, &["", ""], text.len());
}

#[test]
fn climbing_out_makes_a_sibling_of_the_parent() {
    let snippet = html("div>p^span");
    assert_eq!(
        snippet,
        "<div>\n\t<p>${1}</p>\n</div>\n<span>${2}</span>${0}"
    );
    let text = "<div>\n\t<p></p>\n</div>\n<span></span>";
    assert_stops(&snippet, text, &["", ""], text.len());
}

#[test]
fn a_nameless_element_takes_its_parents_implicit_child() {
    let snippet = html("ul>.x");
    assert_eq!(snippet, "<ul>\n\t<li class=\"x\">${1}</li>\n</ul>${0}");
    let text = "<ul>\n\t<li class=\"x\"></li>\n</ul>";
    assert_stops(&snippet, text, &[""], text.len());
    assert_eq!(
        html("table>.r>.c"),
        "<table>\n\t<tr class=\"r\">\n\t\t<td class=\"c\">${1}</td>\n\t</tr>\n</table>${0}"
    );
    assert_eq!(html("p>.x"), "<p><span class=\"x\">${1}</span></p>${0}");
    assert_eq!(html(".x"), "<div class=\"x\">${1}</div>${0}");
}

#[test]
fn numbering_and_inline_elements_on_one_row() {
    let snippet = html("a[href=#]{Item $}*2");
    assert_eq!(
        snippet,
        "<a href=\"#\">Item 1</a><a href=\"#\">Item 2</a>${0}"
    );
    let text = "<a href=\"#\">Item 1</a><a href=\"#\">Item 2</a>";
    assert_stops(&snippet, text, &[], text.len());
    assert_eq!(
        html("h$$@-3*3"),
        "<h05>${1}</h05>\n<h04>${2}</h04>\n<h03>${3}</h03>${0}"
    );
    assert_eq!(
        html("li.i$@3*2"),
        "<li class=\"i3\">${1}</li>\n<li class=\"i4\">${2}</li>${0}"
    );
}

#[test]
fn a_void_element_has_no_end_tag() {
    let snippet = html("img");
    assert_eq!(snippet, "<img src=\"${1}\" alt=\"${2}\">${0}");
    let text = "<img src=\"\" alt=\"\">";
    assert_stops(&snippet, text, &["", ""], text.len());
    assert_eq!(html("br"), "<br>${0}");
    assert_eq!(html("wbr"), "<wbr>${0}");
}

#[test]
fn the_document_snippet() {
    let snippet = html("!");
    assert_eq!(
        snippet,
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n\t<meta charset=\"utf-8\">\n\t<meta name=\"viewport\" content=\"width=${1:device-width}, initial-scale=${2:1.0}\">\n\t<title>${3:Document}</title>\n</head>\n<body>\n\t${4}\n</body>\n</html>${0}"
    );
    let text = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n\t<meta charset=\"utf-8\">\n\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\t<title>Document</title>\n</head>\n<body>\n\t\n</body>\n</html>";
    assert_stops(
        &snippet,
        text,
        &["device-width", "1.0", "Document", ""],
        text.len(),
    );
}

#[test]
fn lorem_is_the_same_every_time() {
    let snippet = html("lorem5");
    assert_eq!(snippet, "Lorem ipsum dolor sit amet.${0}");
    let text = "Lorem ipsum dolor sit amet.";
    assert_stops(&snippet, text, &[], text.len());
    assert_eq!(html("p>lorem5"), "<p>Lorem ipsum dolor sit amet.</p>${0}");
    assert_eq!(html("lipsum5"), snippet);
    let long = html("lorem");
    assert_eq!(long, html("lorem"));
    assert!(long.starts_with("Lorem"));
    assert_eq!(long.trim_end_matches("${0}").split_whitespace().count(), 30);
    // Only the first of a repeat opens with "Lorem ipsum".
    let paragraphs = html("p*2>lorem4");
    let rows: Vec<&str> = paragraphs.lines().collect();
    assert_eq!(rows[0], "<p>Lorem ipsum dolor sit.</p>");
    assert!(!rows[1].contains("Lorem"), "{paragraphs}");
}

#[test]
fn snippets_from_the_table() {
    assert_eq!(
        html("link:css"),
        "<link rel=\"stylesheet\" href=\"${1:style}.css\">${0}"
    );
    // `inp`'s `name=${1} id=${1}` are one stop.
    assert_eq!(
        html("input:email"),
        "<input type=\"email\" name=\"${1}\" id=\"${1}\">${0}"
    );
    assert_eq!(html("btn:s"), "<button type=\"submit\">${1}</button>${0}");
    assert_eq!(html("a"), "<a href=\"${1}\">${2}</a>${0}");
    assert_eq!(
        html("select:d"),
        "<select name=\"${1}\" id=\"${1}\" disabled=\"disabled\">${2}</select>${0}"
    );
    // The snippet's own `${0}` is the final stop.
    assert_eq!(html("c"), "<!-- ${0} -->");
}

#[test]
fn literal_dollars_braces_and_backslashes_are_escaped() {
    let snippet = html("p{a$b\\}c\\\\}");
    assert_eq!(snippet, "<p>a\\$b\\}c\\\\</p>${0}");
    let text = "<p>a$b}c\\</p>";
    assert_stops(&snippet, text, &[], text.len());
}

#[test]
fn attributes_quoted_bare_and_boolean() {
    assert_eq!(
        html("a[title=\"x y\" data-n=1 hidden]"),
        "<a href=\"${1}\" title=\"x y\" data-n=\"1\" hidden=\"hidden\">${2}</a>${0}"
    );
    assert_eq!(html("div[x.]"), "<div x=\"x\">${1}</div>${0}");
    assert_eq!(html("div[!x]"), "<div>${1}</div>${0}");
    assert_eq!(html("div.a.b"), "<div class=\"a b\">${1}</div>${0}");
}

#[test]
fn explicitly_empty_values_are_stops() {
    let snippet = html("div[title=\"\"]{}");
    assert_eq!(snippet, "<div title=\"${1}\">${2}</div>${0}");
    let text = "<div title=\"\"></div>";
    assert_stops(&snippet, text, &["", ""], text.len());
    assert_eq!(html("a[href=]"), "<a href=\"${1}\">${2}</a>${0}");
    // Empty, not absent: a stop, not `hidden="hidden"`.
    let hidden = html("div[hidden=\"\"]");
    assert_eq!(hidden, "<div hidden=\"${1}\">${2}</div>${0}");
    let text = "<div hidden=\"\"></div>";
    assert_stops(&hidden, text, &["", ""], text.len());
    assert_eq!(html("div[hidden]"), "<div hidden=\"hidden\">${1}</div>${0}");
}

#[test]
fn quotes_in_attribute_values_stay_inside_them() {
    assert_eq!(
        html("p[title='say \"hi\"']"),
        "<p title=\"say &quot;hi&quot;\">${1}</p>${0}"
    );
    // A mirror shows the first occurrence's placeholder, so placeholders
    // are encoded too.
    let mirrored = html("div[a='${1:say \"hi\"}' b=${1}]");
    assert_eq!(
        mirrored,
        "<div a=\"${1:say &quot;hi&quot;}\" b=\"${1}\">${2}</div>${0}"
    );
    assert_eq!(
        Snippet::parse(&mirrored).text(),
        "<div a=\"say &quot;hi&quot;\" b=\"say &quot;hi&quot;\"></div>"
    );
    assert_eq!(
        html("p[title=\"it's \\\"x\\\"\"]"),
        "<p title=\"it's &quot;x&quot;\">${1}</p>${0}"
    );
    assert_eq!(html("p[title=it's]"), "<p title=\"it's\">${1}</p>${0}");
}

#[test]
fn void_elements_take_no_content() {
    for abbreviation in ["br{text}", "img>span", "hr/{x}", "div/>p"] {
        let result = expand(abbreviation, &Options::new(Syntax::Html));
        assert!(
            matches!(result, Err(Error::Invalid { .. })),
            "{abbreviation}: {result:?}"
        );
    }
    let wrapped = wrap("br", &["x"], &Options::new(Syntax::Html));
    assert!(matches!(wrapped, Err(Error::Invalid { .. })), "{wrapped:?}");
}

#[test]
fn text_goes_where_a_snippet_puts_its_content() {
    let options = Options::new(Syntax::Html);
    assert_eq!(html("c{x}"), "<!-- x -->${0}");
    assert_eq!(
        wrap("c", &["Hello"], &options).unwrap().snippet,
        "<!-- Hello -->${0}"
    );
    let page = wrap("!", &["Hi"], &options).unwrap().snippet;
    assert!(
        page.starts_with("<!DOCTYPE html>\n<html lang=\"en\">\n"),
        "{page}"
    );
    assert!(page.ends_with("<body>Hi</body>\n</html>${0}"), "{page}");
    assert_eq!(html("a{x}"), "<a href=\"${1}\">x</a>${0}");
}

#[test]
fn wrapping_repeats_over_the_lines() {
    let options = Options::new(Syntax::Html);
    let list = wrap("ul>li*", &["a", "b"], &options).unwrap().snippet;
    assert_eq!(list, "<ul>\n\t<li>a</li>\n\t<li>b</li>\n</ul>${0}");
    let text = "<ul>\n\t<li>a</li>\n\t<li>b</li>\n</ul>";
    assert_stops(&list, text, &[], text.len());
    let boxed = wrap("div.box", &["Hello"], &options).unwrap().snippet;
    assert_eq!(boxed, "<div class=\"box\">Hello</div>${0}");
    let rows = wrap("div", &["a", "b"], &options).unwrap().snippet;
    assert_eq!(rows, "<div>\n\ta\n\tb\n</div>${0}");
    let placed = wrap("ul>li[title=$#]*", &["x", "", "y"], &options)
        .unwrap()
        .snippet;
    assert_eq!(
        placed,
        "<ul>\n\t<li title=\"x\">${1}</li>\n\t<li title=\"y\">${2}</li>\n</ul>${0}"
    );
    let escaped = wrap("p", &["$5"], &options).unwrap().snippet;
    assert_eq!(escaped, "<p>\\$5</p>${0}");
}

#[test]
fn css_is_not_supported_yet() {
    assert_eq!(
        expand("m10", &Options::new(Syntax::Css)),
        Err(Error::Unsupported)
    );
}
