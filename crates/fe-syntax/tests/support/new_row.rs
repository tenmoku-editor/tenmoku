//! The row Enter makes, shared by the tests of [`suggest_indent`].

use fe_buffer::Buffer;
use fe_syntax::{IndentSuggestion, Language, Syntax, suggest_indent};

/// The suggestion for a new blank row after `row`, as Enter at its end makes.
pub(crate) fn after(language: &'static Language, text: &str, row: u32) -> Option<IndentSuggestion> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    lines.insert(row as usize + 1, "");
    let buffer = Buffer::new(&lines.join("\n"));
    let mut syntax = Syntax::new(language, &buffer.snapshot());
    syntax.finish(syntax.parse_job().run());
    suggest_indent(&syntax, buffer.text(), row + 1)
}
