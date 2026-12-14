//! A [`SyntaxDiff`] is in bytes; a diff view is in rows. [`align`] turns it
//! into what the view draws inside each **line** hunk: which left row sits
//! across from which right row, by the tokens they share, which rows hold a
//! novel token, and whether the hunk is only layout. Which rows are hunks is
//! the caller's (`fe_editor`'s `TextDiff`), so staging and applying don't
//! change.

use fe_text::Text;

use std::{cmp::Reverse, ops::Range};

use super::SyntaxDiff;

/// One line hunk's rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HunkRows {
    /// Row pairs in order, top to bottom: (Some(l), Some(r)) across from each
    /// other, (Some(l), None) a left row with a filler across, (None, Some(r)).
    /// Covers every row of the hunk on both sides exactly once.
    pub rows: Vec<(Option<u32>, Option<u32>)>,
    /// Each side's rows in the hunk that hold a novel token, sorted.
    pub novel_rows: [Vec<u32>; 2],
    /// No novel token on either side: only indentation, line breaks or
    /// layout changed. Nor is a token of the hunk matched with one outside
    /// it, as when the line diff and the syntax diff pick different copies of
    /// a repeated row: both sides of the hunk hold the same tokens.
    pub layout_only: bool,
}

/// One side's rows, split as [`Text`] splits them, `\r\n`, `\r` and `\n`,
/// so row numbers agree with `TextDiff`'s.
struct Side {
    /// The side with its line endings normalised to `\n`.
    text: Text,
    /// The offsets in the side as given of the `\r`s of its `\r\n`s, which
    /// `text` hasn't.
    dropped: Vec<usize>,
}

impl Side {
    fn new(text: &str) -> Self {
        Self {
            dropped: text.match_indices("\r\n").map(|(at, _)| at).collect(),
            text: Text::from_file_contents(text).0,
        }
    }

    /// The offset in `text` of offset `at` of the side as given.
    fn normalized(&self, at: usize) -> usize {
        at - self.dropped.partition_point(|&cr| cr < at)
    }

    /// The offset in `text` where `row` starts; the end for the row past the
    /// last.
    fn start(&self, row: u32) -> usize {
        if row >= self.text.row_count() {
            self.text.len()
        } else {
            self.text.row_start(row)
        }
    }

    /// The first and last rows the bytes `range` of the side as given are on.
    fn rows_of(&self, range: &Range<usize>) -> (u32, u32) {
        let row = |at| self.text.offset_to_point(self.normalized(at)).row;
        (row(range.start), row(range.end.max(range.start + 1) - 1))
    }

    /// The items of `items`, sorted and disjoint by `range`, with bytes in
    /// `rows`.
    fn within<'a, T>(
        &'a self,
        items: &'a [T],
        rows: &Range<u32>,
        range: impl Fn(&T) -> &Range<usize> + 'a,
    ) -> impl Iterator<Item = &'a T> {
        let (start, end) = (self.start(rows.start), self.start(rows.end));
        let first = items.partition_point(|item| self.normalized(range(item).end) <= start);
        items[first..]
            .iter()
            .take_while(move |item| self.normalized(range(item).start) < end)
    }
}

/// Aligns the rows of each of `line_hunks`, `(left rows, right rows)`, by
/// `diff`, the syntax diff of `left` and `right`. One [`HunkRows`] per hunk,
/// in the same order.
///
/// Each matched pair of tokens with both ends in the hunk votes for its pair
/// of rows. The rows are linked by the chain of those pairs, increasing on
/// both sides, with the most votes; the rows between two links pair in order
/// if each side has as many, else each sits against a filler. A hunk with no
/// votes pairs first with first, the shorter side padded at the end.
pub fn align(
    left: &str,
    right: &str,
    line_hunks: &[(Range<u32>, Range<u32>)],
    diff: &SyntaxDiff,
) -> Vec<HunkRows> {
    let sides = [Side::new(left), Side::new(right)];
    line_hunks
        .iter()
        .map(|(left, right)| hunk_rows(&sides, [left, right], diff))
        .collect()
}

fn hunk_rows(sides: &[Side; 2], hunk: [&Range<u32>; 2], diff: &SyntaxDiff) -> HunkRows {
    let [left, right] = sides;
    let mut novel_rows: [Vec<u32>; 2] = Default::default();
    for (side, novel) in novel_rows.iter_mut().enumerate() {
        for range in sides[side].within(&diff.novel[side], hunk[side], |range| range) {
            let (first, last) = sides[side].rows_of(range);
            for row in first.max(hunk[side].start)..(last + 1).min(hunk[side].end) {
                if novel.last().is_none_or(|&last| last < row) {
                    novel.push(row);
                }
            }
        }
    }
    let mut layout_only = novel_rows.iter().all(Vec::is_empty);

    // One vote per row a matched pair is on: a comment over several rows
    // votes for each.
    let mut votes = Vec::new();
    for (l, r) in left.within(&diff.matched, hunk[0], |(l, _)| l) {
        let ((l_first, l_last), (r_first, r_last)) = (left.rows_of(l), right.rows_of(r));
        for (l, r) in (l_first..=l_last).zip(r_first..=r_last) {
            match (hunk[0].contains(&l), hunk[1].contains(&r)) {
                (true, true) => votes.push((l, r)),
                (false, false) => {}
                _ => layout_only = false,
            }
        }
    }
    // A right token of the hunk matched with a left one outside it.
    layout_only &= right
        .within(&diff.matched, hunk[1], |(_, r)| r)
        .all(|(l, _)| {
            let (first, last) = left.rows_of(l);
            first < hunk[0].end && last >= hunk[0].start
        });

    HunkRows {
        rows: pair_rows(hunk, &chain(votes, hunk[1])),
        novel_rows,
        layout_only,
    }
}

/// A chain's weight and its last link's index; the heavier is the greater,
/// then the one ending on the higher right row.
type Best = Option<(u64, Reverse<u32>, usize)>;

/// The pairs of rows in `votes` that make the chain, strictly increasing on
/// both sides, with the most votes.
fn chain(mut votes: Vec<(u32, u32)>, right: &Range<u32>) -> Vec<(u32, u32)> {
    // Right rows descending within a left row, so no chain takes two of them.
    votes.sort_unstable_by_key(|&(l, r)| (l, Reverse(r)));
    // Each distinct pair, its count, and the link before it.
    let mut links: Vec<((u32, u32), u64, Option<usize>)> = Vec::new();
    for pair in votes {
        match links.last_mut() {
            Some((last, count, _)) if *last == pair => *count += 1,
            _ => links.push((pair, 1, None)),
        }
    }
    // A Fenwick tree over the right rows: the best chain ending on each
    // prefix of them.
    let mut tree: Vec<Best> = vec![None; right.len() + 1];
    let mut best: Best = None;
    for (ix, link) in links.iter_mut().enumerate() {
        let ((_, r), count, _) = *link;
        let row = (r - right.start) as usize + 1;
        let mut before: Best = None;
        let mut at = row - 1;
        while at > 0 {
            before = before.max(tree[at]);
            at &= at - 1;
        }
        link.2 = before.map(|(_, _, ix)| ix);
        let here = Some((
            count + before.map_or(0, |(weight, _, _)| weight),
            Reverse(r),
            ix,
        ));
        best = best.max(here);
        let mut at = row;
        while at < tree.len() {
            tree[at] = tree[at].max(here);
            at += at.isolate_lowest_one();
        }
    }
    let mut chain = Vec::new();
    let mut next = best.map(|(_, _, ix)| ix);
    while let Some(ix) = next {
        let (pair, _, before) = links[ix];
        chain.push(pair);
        next = before;
    }
    chain.reverse();
    chain
}

/// Every row of `hunk`'s two sides in order, the `links` across from each
/// other.
fn pair_rows(hunk: [&Range<u32>; 2], links: &[(u32, u32)]) -> Vec<(Option<u32>, Option<u32>)> {
    let [left, right] = hunk;
    let mut rows = Vec::with_capacity(left.len().max(right.len()));
    let (mut l, mut r) = (left.start, right.start);
    for &(link_l, link_r) in links {
        between(l..link_l, r..link_r, &mut rows);
        rows.push((Some(link_l), Some(link_r)));
        (l, r) = (link_l + 1, link_r + 1);
    }
    if links.is_empty() {
        for i in 0..left.len().max(right.len()) as u32 {
            let row = |side: &Range<u32>| Some(side.start + i).filter(|row| side.contains(row));
            rows.push((row(left), row(right)));
        }
    } else {
        between(l..left.end, r..right.end, &mut rows);
    }
    rows
}

/// The rows between two links: in pairs if each side has as many, else the
/// left ones then the right ones, each against a filler.
fn between(left: Range<u32>, right: Range<u32>, rows: &mut Vec<(Option<u32>, Option<u32>)>) {
    if left.len() == right.len() {
        rows.extend(left.zip(right).map(|(l, r)| (Some(l), Some(r))));
    } else {
        rows.extend(left.map(|l| (Some(l), None)));
        rows.extend(right.map(|r| (None, Some(r))));
    }
}
