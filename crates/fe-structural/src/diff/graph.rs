// Adapted from difftastic (https://github.com/Wilfred/difftastic) at commit
// 73772cae1be347af12d8628220679253bab589d8, file src/diff/graph.rs.
// Copyright (c) 2021-2025 Wilfred Hughes. Licensed under the MIT License
// (see THIRD_PARTY.md).
//
// Modified for fastedit: vertices are position pairs in a region's own
// arena, not syntax references; the entered-delimiter stack is hash-consed,
// so vertices are told apart by their whole stack rather than its top; the
// costs are the design's (`Edge::cost`), with no punctuation penalty and no
// replaced strings; similarity is a banded edit distance.

//! The graph the syntax diff searches in a region the pre-pass left.
//!
//! A vertex is a pair of positions, the next unvisited node of each side's
//! pre-order walk of the region, with the stack of lists entered to get
//! there. An edge matches the two nodes (or a reworded comment pair),
//! enters two lists with equal delimiters together, or steps over one
//! side's atom or into one side's list as novel. Leaving lists is free and
//! eager: a side at the end of a list it entered alone leaves it, and both
//! sides at the end of lists they entered together leave both.

use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
    ops::Range,
};

use super::{
    Clock, Fallback, Region,
    syntax::{AtomKind, Lowered, Shape},
};

/// No node: past the last sibling, or a list with no children.
pub(super) const NONE: u32 = u32::MAX;

/// The empty stack.
const EMPTY: u32 = 0;

/// Depth differences above this cost no more.
const MAX_DEPTH_COST: u32 = 40;

/// Comments less similar than this, in percent, aren't reported as
/// replaced (difftastic's threshold).
pub(super) const MIN_REPLACED_SIMILARITY: u8 = 21;

/// The most edits the similarity of two comments is worked out to; past it
/// they're taken as entirely different where they differ.
const MAX_EDIT_BAND: usize = 256;

/// A hasher for the search's small integer keys (vertices, stack cells):
/// a multiply and rotate per word, as rustc's `FxHasher` does. The keys are
/// ours, never input text, so SipHash's flooding resistance buys nothing,
/// and hashing is most of the search's time.
#[derive(Default)]
pub(super) struct WordHasher(u64);

impl Hasher for WordHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_u8(&mut self, word: u8) {
        self.write_u64(u64::from(word));
    }

    fn write_u32(&mut self, word: u32) {
        self.write_u64(u64::from(word));
    }

    fn write_u64(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_usize(&mut self, word: usize) {
        self.write_u64(word as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// A map keyed by the search's own integers.
pub(super) type WordMap<K, V> = HashMap<K, V, BuildHasherDefault<WordHasher>>;

/// An edge of the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
    /// Equal subtrees, atom or whole list.
    Unchanged {
        depth_difference: u32,
    },
    /// Two lists with equal delimiters entered together.
    EnterUnchanged {
        depth_difference: u32,
    },
    /// Two comments, `similarity` percent alike.
    ReplacedComment {
        similarity: u8,
    },
    NovelLeft,
    NovelRight,
    /// A list entered on the left alone: its delimiters are novel.
    EnterNovelLeft,
    EnterNovelRight,
}

impl Edge {
    /// The costs, all here so they can be tuned together.
    pub(super) fn cost(self) -> u32 {
        match self {
            Self::Unchanged { depth_difference } => 1 + depth_difference.min(MAX_DEPTH_COST),
            Self::EnterUnchanged { depth_difference } => 100 + depth_difference.min(MAX_DEPTH_COST),
            // Under two novel atoms (600), so a pair is always preferred.
            Self::ReplacedComment { similarity } => 150 + u32::from(100 - similarity.min(100)),
            Self::NovelLeft | Self::NovelRight | Self::EnterNovelLeft | Self::EnterNovelRight => {
                300
            }
        }
    }
}

/// A vertex: each side's position (a node of its [`Tree`], or [`NONE`])
/// and the stack of lists entered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Vertex {
    pub(super) left: u32,
    pub(super) right: u32,
    stack: u32,
}

/// One node of a side's region, in pre-order.
#[derive(Clone, Copy, Debug)]
struct TreeNode {
    /// The node in the side's [`Lowered`] arena.
    id: usize,
    next: u32,
    first_child: u32,
    /// Lists entered from the region's top to this node.
    depth: u32,
}

/// One side of a region: its nodes linked as siblings and children.
pub(super) struct Tree<'a> {
    pub(super) lowered: &'a Lowered,
    text: &'a str,
    nodes: Vec<TreeNode>,
}

impl<'a> Tree<'a> {
    /// The region's `top` siblings and everything under them; the first
    /// top node is node 0.
    fn new(
        lowered: &'a Lowered,
        text: &'a str,
        top: &[usize],
        clock: &mut Clock<'_>,
    ) -> Result<Self, Fallback> {
        let mut nodes: Vec<TreeNode> = Vec::new();
        // Each node's last child added so far, and the top's.
        let mut last_child: Vec<u32> = Vec::new();
        let mut last_top = NONE;
        // (lowered id, parent): pushed in reverse, popped in order.
        let mut stack: Vec<(usize, u32)> = top.iter().rev().map(|&id| (id, NONE)).collect();
        while let Some((id, parent)) = stack.pop() {
            clock.tick(1)?;
            let at = nodes.len() as u32;
            let depth = if parent == NONE {
                0
            } else {
                nodes[parent as usize].depth + 1
            };
            nodes.push(TreeNode {
                id,
                next: NONE,
                first_child: NONE,
                depth,
            });
            last_child.push(NONE);
            let previous = if parent == NONE {
                std::mem::replace(&mut last_top, at)
            } else {
                std::mem::replace(&mut last_child[parent as usize], at)
            };
            if previous != NONE {
                nodes[previous as usize].next = at;
            } else if parent != NONE {
                nodes[parent as usize].first_child = at;
            }
            if let Shape::List { children, .. } = &lowered.nodes[id].shape {
                stack.extend(children.iter().rev().map(|&child| (child, at)));
            }
        }
        Ok(Self {
            lowered,
            text,
            nodes,
        })
    }

    /// The lowered node at `at`.
    pub(super) fn id(&self, at: u32) -> usize {
        self.nodes[at as usize].id
    }

    fn shape(&self, at: u32) -> &Shape {
        &self.lowered.nodes[self.id(at)].shape
    }

    fn is_list(&self, at: u32) -> bool {
        matches!(self.shape(at), Shape::List { .. })
    }

    /// The delimiter texts of the list at `at`.
    fn delimiters(&self, at: u32) -> Option<(Option<&str>, Option<&str>)> {
        match self.shape(at) {
            Shape::List { open, close, .. } => Some((
                open.clone().map(|range| &self.text[range]),
                close.clone().map(|range| &self.text[range]),
            )),
            Shape::Atom { .. } => None,
        }
    }

    /// The comment at `at`, if it is one.
    fn comment(&self, at: u32) -> Option<&str> {
        match self.shape(at) {
            Shape::Atom {
                bytes,
                kind: AtomKind::Comment,
            } => Some(&self.text[bytes.clone()]),
            _ => None,
        }
    }

    /// The bytes of the atom at `at`.
    pub(super) fn atom(&self, at: u32) -> Option<Range<usize>> {
        match self.shape(at) {
            Shape::Atom { bytes, .. } => Some(bytes.clone()),
            Shape::List { .. } => None,
        }
    }

    /// The open and close delimiters of the list at `at`.
    pub(super) fn delimiter_ranges(&self, at: u32) -> [Option<Range<usize>>; 2] {
        match self.shape(at) {
            Shape::List { open, close, .. } => [open.clone(), close.clone()],
            Shape::Atom { .. } => [None, None],
        }
    }
}

/// What a stack cell holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Entry {
    /// A list of one side (in an [`Entry::Either`]'s own stacks).
    List(u32),
    /// Lists entered together, left together.
    Both(u32, u32),
    /// Lists entered on one side alone, since the last [`Entry::Both`]:
    /// the left's and the right's stacks, each side leaving its own.
    Either(u32, u32),
}

/// Persistent stacks, hash-consed: a stack is the id of its top cell, and
/// equal stacks have the same id.
struct Stacks {
    cells: Vec<(Entry, u32)>,
    ids: WordMap<(Entry, u32), u32>,
}

impl Stacks {
    fn new() -> Self {
        Self {
            // Cell 0 is the empty stack's, never read.
            cells: vec![(Entry::List(NONE), EMPTY)],
            ids: WordMap::default(),
        }
    }

    fn push(&mut self, stack: u32, entry: Entry) -> u32 {
        let cells = &mut self.cells;
        *self.ids.entry((entry, stack)).or_insert_with(|| {
            cells.push((entry, stack));
            (cells.len() - 1) as u32
        })
    }

    fn peek(&self, stack: u32) -> Option<Entry> {
        (stack != EMPTY).then(|| self.cells[stack as usize].0)
    }

    fn pop(&self, stack: u32) -> u32 {
        self.cells[stack as usize].1
    }

    fn push_both(&mut self, stack: u32, left: u32, right: u32) -> u32 {
        self.push(stack, Entry::Both(left, right))
    }

    /// Enters `list` on `side` alone.
    fn push_one(&mut self, stack: u32, side: usize, list: u32) -> u32 {
        let (base, mut lists) = match self.peek(stack) {
            Some(Entry::Either(left, right)) => (self.pop(stack), [left, right]),
            _ => (stack, [EMPTY, EMPTY]),
        };
        lists[side] = self.push(lists[side], Entry::List(list));
        self.push(base, Entry::Either(lists[0], lists[1]))
    }

    /// Leaves both sides' lists, if they were entered together last.
    fn pop_both(&self, stack: u32) -> Option<(u32, u32, u32)> {
        match self.peek(stack) {
            Some(Entry::Both(left, right)) => Some((left, right, self.pop(stack))),
            _ => None,
        }
    }

    /// Leaves `side`'s last list, if it was entered alone.
    fn pop_one(&mut self, stack: u32, side: usize) -> Option<(u32, u32)> {
        let Some(Entry::Either(left, right)) = self.peek(stack) else {
            return None;
        };
        let mut lists = [left, right];
        let Some(Entry::List(list)) = self.peek(lists[side]) else {
            return None;
        };
        lists[side] = self.pop(lists[side]);
        let mut rest = self.pop(stack);
        if lists != [EMPTY, EMPTY] {
            rest = self.push(rest, Entry::Either(lists[0], lists[1]));
        }
        Some((list, rest))
    }
}

/// A region's graph: both sides' trees and the stacks made so far.
pub(super) struct Graph<'a> {
    pub(super) trees: [Tree<'a>; 2],
    stacks: Stacks,
    /// Comment pairs' similarities, worked out once each.
    similarity: WordMap<(u32, u32), u8>,
}

impl<'a> Graph<'a> {
    pub(super) fn new(
        sides: &'a [Lowered; 2],
        texts: [&'a str; 2],
        region: &Region,
        clock: &mut Clock<'_>,
    ) -> Result<Self, Fallback> {
        Ok(Self {
            trees: [
                Tree::new(&sides[0], texts[0], &region.left, clock)?,
                Tree::new(&sides[1], texts[1], &region.right, clock)?,
            ],
            stacks: Stacks::new(),
            similarity: WordMap::default(),
        })
    }

    /// Both sides at their first node.
    pub(super) fn start(&mut self) -> Vertex {
        let first = |tree: &Tree<'_>| if tree.nodes.is_empty() { NONE } else { 0 };
        let (left, right) = (first(&self.trees[0]), first(&self.trees[1]));
        // With nothing entered there's no list to leave.
        Vertex {
            left,
            right,
            stack: EMPTY,
        }
    }

    pub(super) fn is_end(vertex: Vertex) -> bool {
        vertex.left == NONE && vertex.right == NONE && vertex.stack == EMPTY
    }

    fn next(&self, side: usize, at: u32) -> u32 {
        self.trees[side].nodes[at as usize].next
    }

    fn first_child(&self, side: usize, at: u32) -> u32 {
        self.trees[side].nodes[at as usize].first_child
    }

    /// Leaves every list a side is at the end of, as far as the stack lets
    /// it, a tick per list left (a deep nest's end leaves many).
    fn leave_lists(
        &mut self,
        mut left: u32,
        mut right: u32,
        mut stack: u32,
        clock: &mut Clock<'_>,
    ) -> Result<Vertex, Fallback> {
        loop {
            if left == NONE
                && let Some((list, rest)) = self.stacks.pop_one(stack, 0)
            {
                left = self.next(0, list);
                stack = rest;
                clock.tick(1)?;
                continue;
            }
            if right == NONE
                && let Some((list, rest)) = self.stacks.pop_one(stack, 1)
            {
                right = self.next(1, list);
                stack = rest;
                clock.tick(1)?;
                continue;
            }
            if left == NONE
                && right == NONE
                && let Some((l, r, rest)) = self.stacks.pop_both(stack)
            {
                left = self.next(0, l);
                right = self.next(1, r);
                stack = rest;
                clock.tick(1)?;
                continue;
            }
            return Ok(Vertex { left, right, stack });
        }
    }

    /// The edges out of `vertex`, into `out`.
    pub(super) fn neighbours(
        &mut self,
        vertex: Vertex,
        clock: &mut Clock<'_>,
        out: &mut Vec<(Edge, Vertex)>,
    ) -> Result<(), Fallback> {
        let Vertex { left, right, stack } = vertex;
        if left != NONE && right != NONE {
            let [l_tree, r_tree] = &self.trees;
            let (l_node, r_node) = (&l_tree.nodes[left as usize], &r_tree.nodes[right as usize]);
            let depth_difference = l_node.depth.abs_diff(r_node.depth);
            let equal =
                l_tree.lowered.nodes[l_node.id].hash == r_tree.lowered.nodes[r_node.id].hash;
            if equal {
                let next =
                    self.leave_lists(self.next(0, left), self.next(1, right), stack, clock)?;
                out.push((Edge::Unchanged { depth_difference }, next));
            } else if let (Some(l), Some(r)) = (l_tree.delimiters(left), r_tree.delimiters(right))
                && l == r
            {
                let entered = self.stacks.push_both(stack, left, right);
                let next = self.leave_lists(
                    self.first_child(0, left),
                    self.first_child(1, right),
                    entered,
                    clock,
                )?;
                out.push((Edge::EnterUnchanged { depth_difference }, next));
            } else if let (Some(l), Some(r)) = (l_tree.comment(left), r_tree.comment(right)) {
                let similarity = match self.similarity.get(&(left, right)) {
                    Some(&similarity) => similarity,
                    None => {
                        let similarity = similarity(l, r, clock)?;
                        self.similarity.insert((left, right), similarity);
                        similarity
                    }
                };
                let next =
                    self.leave_lists(self.next(0, left), self.next(1, right), stack, clock)?;
                out.push((Edge::ReplacedComment { similarity }, next));
            }
        }
        if left != NONE {
            if self.trees[0].is_list(left) {
                let entered = self.stacks.push_one(stack, 0, left);
                let next = self.leave_lists(self.first_child(0, left), right, entered, clock)?;
                out.push((Edge::EnterNovelLeft, next));
            } else {
                let next = self.leave_lists(self.next(0, left), right, stack, clock)?;
                out.push((Edge::NovelLeft, next));
            }
        }
        if right != NONE {
            if self.trees[1].is_list(right) {
                let entered = self.stacks.push_one(stack, 1, right);
                let next = self.leave_lists(left, self.first_child(1, right), entered, clock)?;
                out.push((Edge::EnterNovelRight, next));
            } else {
                let next = self.leave_lists(left, self.next(1, right), stack, clock)?;
                out.push((Edge::NovelRight, next));
            }
        }
        Ok(())
    }
}

/// How alike `a` and `b` are, 0 to 100: one minus their edit distance (in
/// chars) over the longer's length. The distance is worked out to
/// [`MAX_EDIT_BAND`] edits, past which the differing middles count as
/// wholly different, so it's never more than `MAX_EDIT_BAND` times the
/// length.
fn similarity(a: &str, b: &str, clock: &mut Clock<'_>) -> Result<u8, Fallback> {
    // Collecting and trimming are linear in the texts; past that, the
    // banded table ticks row by row.
    clock.tick(2 * (a.len() + b.len()))?;
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let longest = a.len().max(b.len());
    if longest == 0 {
        return Ok(100);
    }
    // The common prefix and suffix cost no edits.
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[prefix..], &b[prefix..]);
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a, b) = (&a[..a.len() - suffix], &b[..b.len() - suffix]);
    let distance = banded_distance(a, b, MAX_EDIT_BAND, clock)?.unwrap_or(a.len().max(b.len()));
    let percent = 100 - (distance * 100).div_ceil(longest).min(100);
    Ok(percent as u8)
}

/// The edit distance of `a` and `b` if it's at most `band`: the DP over
/// the diagonal band only, `O(band * len)`.
fn banded_distance(
    a: &[char],
    b: &[char],
    band: usize,
    clock: &mut Clock<'_>,
) -> Result<Option<usize>, Fallback> {
    if a.len().abs_diff(b.len()) > band {
        return Ok(None);
    }
    let unreached = usize::MAX / 2;
    // row[j]: the distance of a[..i] and b[..j].
    let mut row: Vec<usize> = (0..=b.len())
        .map(|j| if j <= band { j } else { unreached })
        .collect();
    let mut next = vec![unreached; b.len() + 1];
    for i in 1..=a.len() {
        let low = i.saturating_sub(band);
        let high = (i + band).min(b.len());
        clock.tick(high + 1 - low)?;
        // A row reads only the band and the cells just outside it:
        // `next[low - 1]` here, and this row's `high + 1` as the next row's
        // `row[high]`. Every other cell keeps a stale value no row reads, so
        // only these two are reset, keeping a row's cost to the band's width.
        if low == 0 {
            next[0] = i;
        } else {
            next[low - 1] = unreached;
        }
        if high < b.len() {
            next[high + 1] = unreached;
        }
        let mut least = next[low];
        for j in low.max(1)..=high {
            let replace = row[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            next[j] = replace.min(row[j] + 1).min(next[j - 1] + 1);
            least = least.min(next[j]);
        }
        // Any route to the end crosses this row in the band (outside it, it
        // costs more than the band already), so past the band here, past it
        // at the end.
        if least > band {
            return Ok(None);
        }
        std::mem::swap(&mut row, &mut next);
    }
    let distance = row[b.len()];
    Ok((distance <= band).then_some(distance))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distance(a: &str, b: &str, band: usize) -> Option<usize> {
        let mut never = || false;
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        banded_distance(&a, &b, band, &mut Clock::new(&mut never)).unwrap()
    }

    fn similar(a: &str, b: &str) -> u8 {
        let mut never = || false;
        similarity(a, b, &mut Clock::new(&mut never)).unwrap()
    }

    #[test]
    fn banded_distance_is_exact_within_the_band() {
        assert_eq!(distance("kitten", "sitting", 10), Some(3));
        assert_eq!(distance("kitten", "sitting", 3), Some(3));
        assert_eq!(distance("kitten", "sitting", 2), None);
        assert_eq!(distance("", "abc", 3), Some(3));
        assert_eq!(distance("abc", "", 2), None);
        assert_eq!(distance("flaw", "lawn", 4), Some(2));
    }

    /// The full edit-distance table, to check the banded one against.
    fn levenshtein(a: &[char], b: &[char]) -> usize {
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for i in 1..=a.len() {
            let mut next = vec![i; b.len() + 1];
            for j in 1..=b.len() {
                let replace = row[j - 1] + usize::from(a[i - 1] != b[j - 1]);
                next[j] = replace.min(row[j] + 1).min(next[j - 1] + 1);
            }
            row = next;
        }
        row[b.len()]
    }

    #[test]
    fn banded_distance_matches_the_full_table_within_the_band() {
        // Pseudo-random strings over a small alphabet, so edits cluster and
        // the band's edges get used; the rows' stale cells mustn't leak in.
        let mut seed = 0x2545_f491_u32;
        let mut text = |len: usize| -> Vec<char> {
            (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    char::from(b'a' + (seed % 3) as u8)
                })
                .collect()
        };
        for round in 0..300 {
            let a = text(round % 23);
            let b = text((round * 7) % 19);
            let exact = levenshtein(&a, &b);
            for band in [0, 1, 2, 3, 5, 8, 30] {
                let mut never = || false;
                let banded = banded_distance(&a, &b, band, &mut Clock::new(&mut never)).unwrap();
                let want = (exact <= band).then_some(exact);
                assert_eq!(banded, want, "{a:?} vs {b:?}, band {band}");
            }
        }
    }

    #[test]
    fn long_comments_differing_at_both_ends_cost_the_band_not_the_length() {
        // Review F1: clearing whole rows made this quadratic in the length.
        // A changed first and last char defeat the prefix and suffix trims,
        // so the whole middle goes through the banded table. In a debug
        // build this took about 43 s with whole rows cleared and 2.7 s with
        // only the band's edges, so the bound leaves room for a loaded gate.
        let middle: String = (0..200_000)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let a = format!("x{middle}x");
        let b = format!("y{middle}y");
        let started = std::time::Instant::now();
        let mut work = 0;
        let mut count = || {
            work += 1;
            false
        };
        let percent = similarity(&a, &b, &mut Clock::new(&mut count)).unwrap();
        assert_eq!(percent, 100 - (2 * 100usize).div_ceil(a.len()) as u8);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "took {:?}",
            started.elapsed()
        );
        // The clock is still asked as the rows go by.
        assert!(
            work >= 200_000 * MAX_EDIT_BAND / super::super::ASK_EVERY,
            "asked {work} times"
        );
    }

    #[test]
    fn similarity_is_a_percentage_of_the_longer() {
        assert_eq!(similar("abcd", "abcd"), 100);
        assert_eq!(similar("abcd", "wxyz"), 0);
        assert_eq!(similar("", ""), 100);
        // One char of ten changed.
        assert_eq!(similar("aaaaabaaaa", "aaaaacaaaa"), 90);
        // Past the band, the middles count as wholly different.
        let long_a = format!("x{}y", "a".repeat(600));
        let long_b = format!("x{}y", "b".repeat(600));
        assert_eq!(similar(&long_a, &long_b), 0);
    }

    #[test]
    fn stacks_are_hash_consed_and_pop_each_side_alone() {
        let mut stacks = Stacks::new();
        let a = stacks.push_one(EMPTY, 0, 7);
        let b = stacks.push_one(a, 1, 9);
        // Entered in the other order, the same stack.
        let c = stacks.push_one(EMPTY, 1, 9);
        let d = stacks.push_one(c, 0, 7);
        assert_eq!(b, d);
        // Either side leaves alone; the other's list stays.
        let (list, rest) = stacks.pop_one(b, 0).unwrap();
        assert_eq!((list, rest), (7, c));
        assert!(stacks.pop_both(b).is_none());
        let both = stacks.push_both(b, 1, 2);
        assert!(stacks.pop_one(both, 0).is_none());
        assert_eq!(stacks.pop_both(both), Some((1, 2, b)));
    }
}
