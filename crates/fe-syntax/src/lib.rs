//! Syntax trees and highlighting for fastedit, on tree-sitter.
//!
//! - [`Language`]s come from grammar crates, one Cargo feature each, and are
//!   chosen by file name with [`language_for_path`]. Each uses the highlight
//!   and injections queries its grammar ships. Injected languages, such as
//!   Markdown's inline markup and fenced code, are highlighted too.
//!   [`register_language`] adds more at run time, from WebAssembly grammars
//!   (an extension's).
//! - [`Syntax`] keeps a buffer's tree up to date incrementally from
//!   [`fe_buffer::BufferSnapshot`]s. Parsing can run on another thread via
//!   [`ParseJob`], so a UI never has to wait for it. [`SyntaxDriver`] decides
//!   where each reparse runs, starting background ones through a [`Spawner`].
//! - Grammar capture names map onto our own [`Highlight`] vocabulary, which
//!   themes colour (see [`resolve_theme`]).
//! - [`fold_ranges`] and [`fold_range_at`] find the rows a tree's blocks,
//!   bodies, lists and comments span, for folding; [`fold_scopes`] the
//!   ones enclosing some rows, sticky scroll's fallback from the outline.
//! - [`outline`] lists a parsed file's symbols, nested, from our own
//!   per-language outline queries; [`outline_job`] runs it on another thread.
//!   [`outline_scopes`] lists just the items enclosing some rows, for sticky
//!   scroll.
//!   [`definition_objects`] lists the functions and classes around an
//!   offset, with their bodies, for text objects, and [`function_bounds`]
//!   every function's bytes, for motions between them.
//!   [`symbols`] adds fields, enum variants and variables, for a tags index.
//! - [`fence_language`] is the language a Markdown fence's info string names.
//! - [`detect_language`] picks a buffer's language from a modeline
//!   ([`language_name_for_modeline`]), its path, or how it starts;
//!   [`detect_language_associated`] with the language
//!   [`FileAssociations`] (`files.associations`) give its path too.
//! - [`reassigned`] finds the variables and parameters a JavaScript,
//!   TypeScript or Python file assigns again, for an underline;
//!   [`reassigned_job`] runs it on another thread.
//! - [`suggest_indent`] suggests a row's indentation and [`closer_outdents`]
//!   the row a `}` lines up with, from per-language indent queries.
//!
//! This crate must never depend on GPUI.

mod associations;
mod brackets;
mod comment;
mod detect;
mod driver;
mod fence;
mod fold;
mod highlight;
mod imports;
mod indent;
mod injection;
pub mod l10n;
mod language;
mod modeline;
mod outline;
mod parse_limit;
mod parse_str;
mod reassigned;
mod runtime;
mod select;
mod sniff;
mod syntax;
mod textobject;
mod verbs;

pub use associations::{AssociationProblem, FileAssociations, GlobError, association_problem};
pub use brackets::{
    BracketDepth, BracketPair, bracket_depths, bracket_pair, enclosing_bracket_pair,
};
pub use comment::{CommentTokens, auto_pairs, comment_tokens};
pub use detect::{
    detect_language, detect_language_associated, detect_language_name, language_name_for_shebang,
    m_file_missing_language, shebang_program,
};
pub use detect::{is_sniffed_path, sniff_refuses, sniffed_missing_language};
pub use driver::{Spawner, SyntaxDriver};
pub use fence::fence_language;
pub use fold::fold_candidate_closing;
pub use fold::{fold_range_at, fold_ranges, fold_scopes};
pub use highlight::{Highlight, HighlightSpan, Highlights, resolve_theme};
pub use imports::{ImportsError, module_specifiers, module_specifiers_supported};
pub use indent::{IndentSuggestion, closer_outdents, suggest_indent};
pub use injection::{EmbeddedRegion, EmbeddedRegions, InjectedNode};
pub use language::{
    Language, built_in_language_names, language_by_name, language_for_path, language_name_for_path,
    language_names, loaded_language,
};
pub use modeline::language_name_for_modeline;
pub use outline::{
    MAX_OUTLINE_ITEMS, NoOutline, Outline, OutlineItem, OutlineJob, OutlineKind, definition_names,
    outline, outline_job, outline_scopes, outline_supported, symbols, symbols_job,
    symbols_supported,
};
pub use parse_limit::TREE_BUDGET_BYTES;
pub use parse_str::parse_str;
pub use reassigned::{
    NoReassigned, Reassigned, ReassignedJob, reassigned, reassigned_job, reassigned_supported,
};
pub use runtime::{
    Clash, GrammarDeadlines, GrammarError, GrammarSpec, MAX_GRAMMAR_BYTES, WasmStats,
    register_language, register_language_reporting, set_grammar_deadlines, unregister_language,
    wasm_stats,
};
pub use select::larger_syntax_node;
pub use syntax::{ParseJob, Parsed, Syntax, TREE_BYTES_PER_NODE};
pub use textobject::{
    DefinitionKind, DefinitionObject, definition_objects, definition_objects_counted,
    function_bounds,
};

#[cfg(test)]
mod tests;
