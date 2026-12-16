//! Wrap with Abbreviation: `$` numbers the copies one per line, blank lines
//! make none.

use fe_emmet::{Options, Syntax, wrap};

#[test]
fn numbering_follows_the_lines() {
    let options = Options::new(Syntax::Html);
    let list = wrap("ul>li.item$*", &["a", "b", "c"], &options).unwrap();
    assert_eq!(
        list.snippet,
        "<ul>\n\t<li class=\"item1\">a</li>\n\t<li class=\"item2\">b</li>\n\t<li class=\"item3\">c</li>\n</ul>${0}"
    );
    let skipped = wrap("li.n$*", &["a", "", "b"], &options).unwrap();
    assert_eq!(
        skipped.snippet,
        "<li class=\"n1\">a</li>\n<li class=\"n2\">b</li>${0}"
    );
}
