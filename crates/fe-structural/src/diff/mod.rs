//! Syntax-aware diff: both sides parsed, each tree lowered to delimiter
//! lists and atoms (`syntax.rs`), and identical subtrees matched across the
//! sides (`unchanged.rs`), so a re-indented, re-wrapped or reformatted block
//! has no novel tokens. What that pre-pass leaves unmatched, runs of
//! siblings inside matched delimiters, is diffed region by region with a
//! shortest-path search over pairs of syntax positions (`graph.rs`,
//! `dijkstra.rs`), so an edited region has novel tokens only where it
//! changed. A diff is in bytes; `align.rs` turns it into the rows a diff
//! view draws inside each line hunk.
//!
//! The approach follows difftastic's design (Wilfred Hughes). The search
//! and its graph adapt difftastic's code; their file headers and
//! THIRD_PARTY.md say from where.

mod align;
mod dijkstra;
mod graph;
mod syntax;
mod unchanged;

pub use align::{HunkRows, align};

use std::{cell::Cell, ops::Range};

use syntax::{Lowered, Shape};

use fe_syntax::Language;

/// When a syntax diff gives up, so the caller falls back to a text diff.
#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    /// Either side over this many bytes isn't parsed.
    pub max_bytes: usize,
    /// Either side lowered to more nodes than this isn't diffed, nor a
    /// diff whose search makes more vertices than this, all its regions
    /// together.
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
    /// A side lowered to more than [`Limits::max_vertices`] nodes, or the
    /// search made more vertices than that.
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
    /// Comments reworded: a left comment with the right comment it was
    /// paired with, sorted by left, the order the same on both sides. Both
    /// are in [`Self::novel`] too, as one atom each; this says which old
    /// comment became which new one, for a finer diff of their words.
    pub replaced: Vec<(Range<usize>, Range<usize>)>,
}

/// Units of work between asks of the clock.
const ASK_EVERY: usize = 4096;

/// The `out_of_time` closure, asked as work is done.
struct Clock<'a> {
    out_of_time: &'a mut dyn FnMut() -> bool,
    work: usize,
}

impl<'a> Clock<'a> {
    fn new(out_of_time: &'a mut dyn FnMut() -> bool) -> Self {
        Self {
            out_of_time,
            work: 0,
        }
    }

    /// Counts `units` of work done, asking the clock each [`ASK_EVERY`].
    fn tick(&mut self, units: usize) -> Result<(), Fallback> {
        let before = self.work / ASK_EVERY;
        self.work += units;
        if self.work / ASK_EVERY != before {
            self.ask()?;
        }
        Ok(())
    }

    fn ask(&mut self) -> Result<(), Fallback> {
        if (self.out_of_time)() {
            return Err(Fallback::OutOfTime);
        }
        Ok(())
    }
}

/// `items` copied, the clock ticked a chunk at a time.
fn copied<T: Clone>(items: &[T], clock: &mut Clock<'_>) -> Result<Vec<T>, Fallback> {
    let mut out = Vec::with_capacity(items.len());
    for chunk in items.chunks(ASK_EVERY) {
        clock.tick(chunk.len())?;
        out.extend_from_slice(chunk);
    }
    Ok(out)
}

/// Sorts `items` by `key`, stably, asking the clock as it goes: runs of
/// [`ASK_EVERY`] items are sorted, then merged pairwise, a tick per item
/// moved, so no step between asks is longer than one small sort.
fn sort_by_key<T: Clone, K: Ord>(
    items: &mut Vec<T>,
    key: impl Fn(&T) -> K,
    clock: &mut Clock<'_>,
) -> Result<(), Fallback> {
    for chunk in items.chunks_mut(ASK_EVERY) {
        clock.tick(chunk.len())?;
        chunk.sort_by_key(&key);
    }
    let len = items.len();
    let mut width = ASK_EVERY;
    let mut merged = Vec::with_capacity(len);
    while width < len {
        merged.clear();
        for start in (0..len).step_by(2 * width) {
            let middle = (start + width).min(len);
            let end = (start + 2 * width).min(len);
            let (mut a, mut b) = (start, middle);
            while a < middle || b < end {
                clock.tick(1)?;
                // Ties from the left run first, so the sort is stable.
                let take_left = b == end || (a < middle && key(&items[a]) <= key(&items[b]));
                let at = if take_left { &mut a } else { &mut b };
                merged.push(items[*at].clone());
                *at += 1;
            }
        }
        std::mem::swap(items, &mut merged);
        width *= 2;
    }
    Ok(())
}

/// What the pre-pass left: a run of siblings on each side, neither empty,
/// with no subtree in common, inside delimiters it matched.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Region {
    left: Vec<usize>,
    right: Vec<usize>,
}

/// The byte ranges of the atoms and delimiters in node `id`, in order.
fn atoms(
    lowered: &Lowered,
    id: usize,
    out: &mut Vec<Range<usize>>,
    clock: &mut Clock<'_>,
) -> Result<(), Fallback> {
    // A node, or a list's close delimiter still to come.
    let mut stack = vec![(id, false)];
    while let Some((id, close)) = stack.pop() {
        clock.tick(1)?;
        match &lowered.nodes[id].shape {
            Shape::Atom { bytes, .. } => out.push(bytes.clone()),
            Shape::List { close: range, .. } if close => out.extend(range.clone()),
            Shape::List {
                open,
                children,
                close,
            } => {
                out.extend(open.clone());
                // Pushed in reverse, so popped in order.
                if close.is_some() {
                    stack.push((id, true));
                }
                stack.extend(children.iter().rev().map(|&child| (child, false)));
            }
        }
    }
    Ok(())
}

/// Diffs `left` and `right`, both in `language`, by syntax.
///
/// Each side is parsed with [`fe_syntax::parse_str`] and lowered to lists
/// (a node's children, with its brackets as delimiters) and atoms (tokens,
/// comments, strings, syntax errors). Subtrees equal on both sides, apart
/// from whitespace, are matched whole; where they differ, lists with the
/// same delimiters are compared child by child. Each run of siblings left
/// over is diffed by the cheapest route through it, matching what it can
/// token by token, entering lists together or one side alone (so code
/// wrapped in a new block lines up with the other side's), and pairing
/// reworded comments. The rest is novel.
///
/// `out_of_time` is asked as the sides are parsed and diffed; once it says
/// `true` the diff stops with [`Fallback::OutOfTime`]. A search that makes
/// more than [`Limits::max_vertices`] vertices stops with
/// [`Fallback::GraphLimit`].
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
    let texts = [left, right];
    let mut clock = Clock::new(&mut ask);
    let (mut out, regions) = unchanged::diff(&sides, texts, &mut clock)?;
    let mut vertices = 0;
    for region in &regions {
        clock.ask()?;
        dijkstra::diff_region(
            &sides,
            texts,
            region,
            limits.max_vertices,
            &mut vertices,
            &mut clock,
            &mut out,
        )?;
    }
    for novel in &mut out.novel {
        sort_by_key(novel, |range| range.start, &mut clock)?;
    }
    sort_by_key(&mut out.matched, |(left, _)| left.start, &mut clock)?;
    sort_by_key(&mut out.replaced, |(left, _)| left.start, &mut clock)?;
    // Asked after the last of the work, so a diff that ran out of time is
    // never returned.
    clock.ask()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_by_key_is_stable_and_asks_as_it_merges() {
        // T880 F2: past one run, the merge asks the clock between items.
        let len = 5 * ASK_EVERY + 17;
        // Keys descending, each twice, the second copy marked.
        let items: Vec<(usize, bool)> = (0..len).map(|i| ((len - i) / 2, i % 2 == 1)).collect();
        let mut asks = 0;
        let mut count = || {
            asks += 1;
            false
        };
        let mut sorted = items.clone();
        sort_by_key(&mut sorted, |&(key, _)| key, &mut Clock::new(&mut count)).unwrap();
        let mut expected = items.clone();
        expected.sort_by_key(|&(key, _)| key);
        assert_eq!(sorted, expected);
        // Every item ticked once in its run's sort and once in each of three
        // merge passes.
        assert!(asks >= 4 * len / ASK_EVERY, "{asks}");
        let total = asks;
        for stop_at in [1, total / 2, total] {
            let mut asks = 0;
            let mut stop = || {
                asks += 1;
                asks >= stop_at
            };
            let mut items = items.clone();
            assert_eq!(
                sort_by_key(&mut items, |&(key, _)| key, &mut Clock::new(&mut stop)),
                Err(Fallback::OutOfTime)
            );
        }
        // Short and empty.
        let mut never = || false;
        let mut few = vec![3, 1, 2];
        sort_by_key(&mut few, |&x| x, &mut Clock::new(&mut never)).unwrap();
        assert_eq!(few, [1, 2, 3]);
        let mut none: Vec<u8> = Vec::new();
        sort_by_key(&mut none, |&x| x, &mut Clock::new(&mut never)).unwrap();
    }
}
