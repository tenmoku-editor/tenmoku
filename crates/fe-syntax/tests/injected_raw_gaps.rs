//! A fenced block whose language resolved draws what that language leaves
//! uncaptured in the editor's ink, as in a file of that language, not in the
//! block's `markup.raw`; a fence in a language we lack keeps it (T2461).
#![cfg(all(feature = "markdown", feature = "python"))]

use fe_buffer::Buffer;
use fe_syntax::{Syntax, language_by_name};

#[test]
fn a_python_fence_leaves_its_parens_out_of_markup_raw() {
    language_by_name("python").unwrap();
    let text = "```python\nprint(\"hello\")\n```\n\n```mermaid\ngraph (TD)\n```\n";
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(language_by_name("markdown").unwrap(), &buffer.snapshot());
    syntax.finish(syntax.parse_job().run());
    let spans = syntax.highlights(0..text.len());
    let raw = |at: usize| {
        spans
            .iter()
            .any(|span| span.range.contains(&at) && span.highlight.name() == "markup.raw")
    };

    let call = text.find("(\"hello\")").unwrap();
    assert!(!raw(call), "assertion: `(` is out of markup.raw: {spans:?}");
    let close = call + "(\"hello\"".len();
    assert!(
        !raw(close),
        "assertion: `)` is out of markup.raw: {spans:?}"
    );
    let unknown = text.find("(TD)").unwrap();
    assert!(
        raw(unknown),
        "assertion: a fence in a language we lack stays markup.raw: {spans:?}"
    );
}
