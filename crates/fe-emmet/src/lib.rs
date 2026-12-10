//! Emmet abbreviations (`ul>li.item*3`, `div#main.wrap`, `p{text}`, `lorem`)
//! expanded to text in the LSP snippet grammar, which the editor's snippet
//! engine (`fe_editor::snippet`) inserts and walks with Tab. Headless: no
//! GPUI, no editor types.
//!
//! - [`extract`] finds the abbreviation before the caret, as Emmet's
//!   extract-abbreviation does.
//! - [`expand`] expands it; [`wrap`] expands it around lines of text, as
//!   Emmet's "Wrap with Abbreviation" does.
//! - [`is_known`] says whether a bare word is worth expanding.
//!
//! The grammar and output follow Emmet's reference implementation
//! (`@emmetio/abbreviation` and `emmet`'s markup formatter, MIT), written
//! here from its behaviour; its snippet table and lorem vocabulary are
//! copied into `data/` ([`data`] says from where). [`Syntax::Css`] expands
//! CSS abbreviations (`m10-20`, `bgc#fff`, `d:f`, joined by `+`) to
//! `property: value;` rows with the same tabstops; [`wrap`] is markup only,
//! [`Error::Unsupported`] for CSS.
//!
//! The output: each empty attribute value and each empty element's content
//! is a tabstop, numbered in document order, as are a snippet's own fields
//! (`${1:style}`); fields a snippet numbers alike are one stop, as
//! `inp`'s `name` and `id`. The first `${0}` a snippet gives is the final
//! stop; without one, `${0}` is added at the end. Literal `$`, `}` and `\`
//! are escaped. Each indent level is a `\t` and rows are joined by `\n`,
//! for the snippet engine to turn into the buffer's indent unit and row
//! indentation; inline elements (`a`, `span`, `em`, …) stay on their
//! parent's row, as Emmet's `inlineElements` list says.
//!
//! Hostile input is bounded: at most [`MAX_ELEMENTS`] elements,
//! [`MAX_OUTPUT`] bytes of output and [`MAX_DEPTH`] levels of nesting,
//! else [`Error::TooLarge`]; parsing is one pass over the input. Malformed
//! input is an [`Error::Invalid`], never a panic.

mod css;
mod data;
mod extract;
mod lorem;
mod markup;
mod parse;

use std::fmt;

/// The language an abbreviation is expanded for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Syntax {
    Html,
    /// JSX and TSX: `className`, `htmlFor`, void elements closed with `/>`.
    Jsx,
    /// Stylesheets: `m10` is `margin: 10px;`.
    Css,
}

/// How a void element (`br`, `img`, …) is written in [`Syntax::Html`]; JSX
/// always writes `<br />`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SelfClosing {
    /// `<br>`.
    #[default]
    Html,
    /// `<br />`.
    Xhtml,
}

/// How [`expand`] and [`wrap`] write their output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Options {
    pub syntax: Syntax,
    pub self_closing: SelfClosing,
}

impl Options {
    /// The defaults for `syntax`.
    pub fn new(syntax: Syntax) -> Options {
        Options {
            syntax,
            self_closing: SelfClosing::default(),
        }
    }
}

/// An abbreviation found before the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extracted {
    /// Where it starts: a byte offset in the text searched.
    pub start: usize,
    pub abbreviation: String,
}

/// An expanded abbreviation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expansion {
    /// LSP snippet text: tabstops, `\t` indents, `\n` rows.
    pub snippet: String,
}

/// Why an abbreviation can't be expanded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// It isn't a valid abbreviation: an unclosed `[`, `{` or `(`, an
    /// operator with nothing after it, content in a void element
    /// (`br{x}`), and the like.
    Invalid {
        /// Byte offset in the abbreviation; 0 for what is wrong with the
        /// expansion as a whole, as a void element's content.
        at: usize,
        message: &'static str,
    },
    /// Its expansion would pass [`MAX_ELEMENTS`], [`MAX_OUTPUT`] or
    /// [`MAX_DEPTH`], unroll too many repeats of nothing, or number past
    /// what fits in a `usize` (`$@99999999999999999999`).
    TooLarge,
    /// The syntax isn't supported for this call: [`wrap`] in CSS.
    Unsupported,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid { at, message } => {
                write!(f, "invalid abbreviation at byte {at}: {message}")
            }
            Error::TooLarge => f.write_str("the abbreviation expands to too much"),
            Error::Unsupported => f.write_str("abbreviations aren't supported in this syntax"),
        }
    }
}

impl std::error::Error for Error {}

/// The most elements an expansion makes, counting repeats and snippets.
pub const MAX_ELEMENTS: usize = 1_000;

/// The most bytes of snippet text an expansion makes.
pub const MAX_OUTPUT: usize = 256 * 1024;

/// How deep elements and groups nest, as written.
pub const MAX_DEPTH: usize = 64;

/// The abbreviation ending at the end of `before_caret` (the caret's row up
/// to the caret), as Emmet's extract-abbreviation finds it: back over
/// abbreviation characters, with `[ ]`, `{ }` and `( )` balanced and
/// anything inside them kept (quoted values and `\`-escaped characters
/// whole), stopping at whitespace outside them, at a `(` that closes
/// nothing (`return (ul>li` gives `ul>li`) or at a `>` that ends a tag
/// (`<div>ul>li` gives `ul>li`). `None` if there's none, or the brackets
/// don't balance (`div[title`).
pub fn extract(before_caret: &str, syntax: Syntax) -> Option<Extracted> {
    extract::extract(before_caret, syntax)
}

/// `abbreviation` expanded.
pub fn expand(abbreviation: &str, options: &Options) -> Result<Expansion, Error> {
    match options.syntax {
        Syntax::Css => css::expand(abbreviation),
        Syntax::Html | Syntax::Jsx => markup::expand(abbreviation, None, options),
    }
}

/// `abbreviation` expanded around `content`, its lines, as Emmet's "Wrap
/// with Abbreviation" does: an element repeated with a bare `*` repeats
/// once a non-blank line, each in its own copy (`ul>li*`); `$#` is where a
/// line goes; otherwise every line goes in the deepest last element
/// (`div.box`).
pub fn wrap(abbreviation: &str, content: &[&str], options: &Options) -> Result<Expansion, Error> {
    markup::expand(abbreviation, Some(content), options)
}

/// Whether a bare word (no operator) is worth expanding: a known HTML
/// element, a snippet name (`a:link`, `!`) or lorem ipsum (`lorem`,
/// `lorem10`). `foo` isn't. In [`Syntax::Css`], a `css.json` key (`df`,
/// `pos:a`) or a property the word abbreviates (`bgi`); `zzz` isn't.
pub fn is_known(word: &str, syntax: Syntax) -> bool {
    match syntax {
        Syntax::Html | Syntax::Jsx => {
            data::is_html_element(word)
                || data::snippet(word).is_some()
                || lorem::words(word).is_some()
        }
        Syntax::Css => css::is_known(word),
    }
}
