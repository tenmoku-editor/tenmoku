//! Syntax-aware diff, part one: both sides parsed, each tree lowered to
//! delimiter lists and atoms (`syntax.rs`), and identical subtrees matched
//! across the sides (`unchanged.rs`), so a re-indented, re-wrapped or
//! reformatted block has no novel tokens and an edited one has novel tokens
//! only in the subtrees that changed. What the pre-pass leaves unmatched is
//! novel wholesale.
//!
//! The approach follows difftastic's design (Wilfred Hughes); no code is
//! taken from it.

mod syntax;
mod unchanged;

use std::{cell::Cell, ops::Range};

use fe_syntax::Language;

/// When a syntax diff gives up, so the caller falls back to a text diff.
#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    /// Either side over this many bytes isn't parsed.
    pub max_bytes: usize,
    /// Either side lowered to more nodes than this isn't diffed.
    pub max_vertices: usize,
    /// The share of a side's bytes, 0 to 1, that may be in syntax errors.
    pub max_error_share: f32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 256 * 1024,
            max_vertices: 1_000_000,
            max_error_share: 0.2,
        }
    }
}

/// Why there is no syntax diff, so the caller shows a text diff instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fallback {
    /// The file has no language to parse it with (the caller's to say:
    /// [`syntax_diff`] is given one).
    NoLanguage,
    /// A side is over [`Limits::max_bytes`].
    TooLarge,
    /// A side couldn't be parsed.
    ParseFailed,
    /// More of a side than [`Limits::max_error_share`] is syntax errors.
    TooManyErrors,
    /// A side lowered to more than [`Limits::max_vertices`] nodes.
    GraphLimit,
    /// The `out_of_time` closure said to stop.
    OutOfTime,
}

/// Which tokens of each side are novel and which are matched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyntaxDiff {
    /// Per side (left, right): the byte ranges of the atoms and delimiters
    /// the other side has no match for. Sorted, disjoint, never whitespace;
    /// one range per atom, so neighbours may touch.
    pub novel: [Vec<Range<usize>>; 2],
    /// Matched atoms and delimiters, a left range with the right range it
    /// matches, sorted by left. The order is the same on both sides. The
    /// two texts are equal, but for a comment moved to another indent,
    /// whose later lines' indents moved with it.
    pub matched: Vec<(Range<usize>, Range<usize>)>,
}

/// Diffs `left` and `right`, both in `language`, by syntax.
///
/// Each side is parsed with [`fe_syntax::parse_str`] and lowered to lists
/// (a node's children, with its brackets as delimiters) and atoms (tokens,
/// comments, strings, syntax errors). Subtrees equal on both sides, apart
/// from whitespace, are matched whole; where they differ, lists with the
/// same delimiters are compared child by child, and a side that wraps or
/// unwraps the other's code is opened up until the code lines up. The rest
/// is novel.
///
/// `out_of_time` is asked as the sides are parsed and diffed; once it says
/// `true` the diff stops with [`Fallback::OutOfTime`].
pub fn syntax_diff(
    language: &Language,
    left: &str,
    right: &str,
    limits: &Limits,
    mut out_of_time: impl FnMut() -> bool,
) -> Result<SyntaxDiff, Fallback> {
    if left.len() > limits.max_bytes || right.len() > limits.max_bytes {
        return Err(Fallback::TooLarge);
    }
    // Sticky: once it has said to stop, it isn't asked again.
    let stopped = Cell::new(false);
    let mut ask = || {
        if !stopped.get() && out_of_time() {
            stopped.set(true);
        }
        stopped.get()
    };
    let mut lower = |text: &str| -> Result<syntax::Lowered, Fallback> {
        let tree = fe_syntax::parse_str(language, text, &mut ask);
        let Some(tree) = tree else {
            return Err(if stopped.get() {
                Fallback::OutOfTime
            } else {
                Fallback::ParseFailed
            });
        };
        syntax::lower(language, &tree, text, limits, &mut ask)
    };
    let sides = [lower(left)?, lower(right)?];
    unchanged::diff(&sides, [left, right], &mut ask)
}
