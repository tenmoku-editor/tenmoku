//! The unchanged pre-pass: subtrees equal on both sides matched whole, by
//! their structural hashes.
//!
//! At each level the common prefix and suffix of the children are matched,
//! then the rest by an LCS of hashes (imara-diff's Myers: Histogram rescans
//! the region per hunk, quadratic on interleaved changes). In each replaced
//! run, lists paired one to one with the same kind and delimiters are
//! compared child by child. A run replaced by nothing is novel; any other
//! is a [`Region`] for the graph search (`dijkstra.rs`), which can enter a
//! list on one side alone, so code wrapped in a new block on one side lines
//! up with the other side's code.
//!
//! Work is a stack of sequence pairs, not recursion, so a deep tree can't
//! overflow the stack.
//!
//! Every step is bounded or interruptible: the clock is asked every
//! [`ASK_EVERY`](super::ASK_EVERY) units of work (an item hashed, an atom
//! listed, an anchor placed, an item copied or sorted), never charged for a
//! whole sequence up front. The one step that can't ask, a Myers LCS, is
//! only run on at most [`MAX_LCS_ITEMS`] items a side; a longer sequence is
//! first cut at the items that are unique on both sides (as patience diff
//! does), and between those anchors diffed again. With no such items, it is
//! diffed a window of [`MAX_LCS_ITEMS`] at a time.

use imara_diff::{Algorithm, Diff, InternedInput};

use std::{collections::HashMap, ops::Range};

use super::{
    Clock, Fallback, Region, SyntaxDiff, atoms, copied, sort_by_key,
    syntax::{Lowered, Shape},
};

/// The most items a side a Myers LCS is run on. Myers' work is at most
/// `(n + m) * d` steps, `d <= n + m`, so about 16 million here, a few
/// milliseconds.
const MAX_LCS_ITEMS: usize = 2048;

/// Sequences of sibling node ids to diff, a pair at a time.
type Work = Vec<(Vec<usize>, Vec<usize>)>;

struct Side<'a> {
    lowered: &'a Lowered,
    text: &'a str,
}

impl Side<'_> {
    fn delimiter(&self, id: usize, open: bool) -> Option<Range<usize>> {
        match &self.lowered.nodes[id].shape {
            Shape::List {
                open: o, close: c, ..
            } => if open { o } else { c }.clone(),
            Shape::Atom { .. } => None,
        }
    }

    fn hashes(&self, items: &[usize], clock: &mut Clock<'_>) -> Result<Vec<u64>, Fallback> {
        clock.tick(items.len())?;
        Ok(items
            .iter()
            .map(|&id| self.lowered.nodes[id].hash)
            .collect())
    }

    /// The kind and delimiter texts of a list, if `id` is one.
    fn list_key(&self, id: usize) -> Option<(u16, Option<&str>, Option<&str>)> {
        let node = &self.lowered.nodes[id];
        match &node.shape {
            Shape::List { open, close, .. } => Some((
                node.kind,
                open.clone().map(|range| &self.text[range]),
                close.clone().map(|range| &self.text[range]),
            )),
            Shape::Atom { .. } => None,
        }
    }

    fn children(&self, id: usize) -> &[usize] {
        match &self.lowered.nodes[id].shape {
            Shape::List { children, .. } => children,
            Shape::Atom { .. } => &[],
        }
    }
}

struct PrePass<'a, 'c> {
    sides: [Side<'a>; 2],
    clock: &'a mut Clock<'c>,
    out: SyntaxDiff,
    regions: Vec<Region>,
    /// Scratch for [`Self::matched`].
    scratch: [Vec<Range<usize>>; 2],
}

impl PrePass<'_, '_> {
    /// Matches two items with equal hashes, atom by atom.
    fn matched(&mut self, left: usize, right: usize) -> Result<(), Fallback> {
        let [l, r] = &mut self.scratch;
        l.clear();
        r.clear();
        atoms(self.sides[0].lowered, left, l, self.clock)?;
        atoms(self.sides[1].lowered, right, r, self.clock)?;
        let common = l.len().min(r.len());
        self.out
            .matched
            .extend(l.drain(..common).zip(r.drain(..common)));
        // Only on a hash collision.
        self.out.novel[0].append(l);
        self.out.novel[1].append(r);
        Ok(())
    }

    fn novel(&mut self, side: usize, items: &[usize]) -> Result<(), Fallback> {
        for &item in items {
            atoms(
                self.sides[side].lowered,
                item,
                &mut self.out.novel[side],
                self.clock,
            )?;
        }
        Ok(())
    }

    /// Diffs one pair of sequences, pushing the pairs left to diff on
    /// `work`.
    fn sequence(
        &mut self,
        left: &[usize],
        right: &[usize],
        work: &mut Work,
    ) -> Result<(), Fallback> {
        let lh = self.sides[0].hashes(left, self.clock)?;
        let rh = self.sides[1].hashes(right, self.clock)?;
        let limit = lh.len().min(rh.len());
        let mut prefix = 0;
        while prefix < limit && lh[prefix] == rh[prefix] {
            self.matched(left[prefix], right[prefix])?;
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < limit - prefix && lh[lh.len() - 1 - suffix] == rh[rh.len() - 1 - suffix] {
            self.matched(
                left[left.len() - 1 - suffix],
                right[right.len() - 1 - suffix],
            )?;
            suffix += 1;
        }
        let (left, right) = (
            &left[prefix..left.len() - suffix],
            &right[prefix..right.len() - suffix],
        );
        let (lh, rh) = (
            &lh[prefix..lh.len() - suffix],
            &rh[prefix..rh.len() - suffix],
        );
        if left.is_empty() || right.is_empty() {
            return self.replaced(left, right, work);
        }
        if left.len() > MAX_LCS_ITEMS || right.len() > MAX_LCS_ITEMS {
            return self.anchored(left, right, lh, rh, work);
        }
        let pairs = self.lcs(lh, rh)?;
        let (l, r) = self.keep(left, right, &pairs, work)?;
        self.replaced(&left[l..], &right[r..], work)
    }

    /// The pairs of equal items an LCS of `lh` and `rh` (at most
    /// [`MAX_LCS_ITEMS`] a side) matches, in order.
    fn lcs(&mut self, lh: &[u64], rh: &[u64]) -> Result<Vec<(usize, usize)>, Fallback> {
        let mut input = InternedInput::default();
        input.update_before(lh.iter().copied());
        input.update_after(rh.iter().copied());
        let diff = Diff::compute(Algorithm::Myers, &input);
        self.clock.ask()?;
        let mut pairs = Vec::new();
        let (mut at_left, mut at_right) = (0usize, 0usize);
        let ends = diff.hunks().map(|hunk| (hunk.before, hunk.after)).chain([(
            lh.len() as u32..lh.len() as u32,
            rh.len() as u32..rh.len() as u32,
        )]);
        for (before, after) in ends {
            // What's between hunks is equal.
            let equal = (at_left..before.start as usize).zip(at_right..after.start as usize);
            self.clock.tick(equal.len())?;
            pairs.extend(equal);
            (at_left, at_right) = (before.end as usize, after.end as usize);
        }
        Ok(pairs)
    }

    /// Matches `pairs` (indices into `left` and `right`, in order), each
    /// stretch before and between them a replaced run. Returns where the
    /// sides are after the last pair.
    fn keep(
        &mut self,
        left: &[usize],
        right: &[usize],
        pairs: &[(usize, usize)],
        work: &mut Work,
    ) -> Result<(usize, usize), Fallback> {
        let (mut at_left, mut at_right) = (0usize, 0usize);
        for &(l, r) in pairs {
            // Nothing in these stretches is equal, or the LCS would be
            // longer.
            self.replaced(&left[at_left..l], &right[at_right..r], work)?;
            self.matched(left[l], right[r])?;
            (at_left, at_right) = (l + 1, r + 1);
        }
        Ok((at_left, at_right))
    }

    /// A sequence too long for one LCS: the items unique to one place on
    /// each side are matched, the longest run of them in the same order on
    /// both, and the stretches between them diffed again. With none, it's
    /// diffed a window at a time ([`Self::windowed`]).
    fn anchored(
        &mut self,
        left: &[usize],
        right: &[usize],
        lh: &[u64],
        rh: &[u64],
        work: &mut Work,
    ) -> Result<(), Fallback> {
        // Per hash: how often on each side, and where last.
        let mut seen: HashMap<u64, [(u32, usize); 2]> = HashMap::new();
        for (side, hashes) in [lh, rh].into_iter().enumerate() {
            for (at, &hash) in hashes.iter().enumerate() {
                self.clock.tick(1)?;
                let entry = &mut seen.entry(hash).or_default()[side];
                entry.0 += 1;
                entry.1 = at;
            }
        }
        // Unique on both sides, in left order: (left, right).
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for &hash in lh {
            self.clock.tick(1)?;
            if let Some(&[(1, l), (1, r)]) = seen.get(&hash) {
                pairs.push((l, r));
            }
        }
        sort_by_key(&mut pairs, |&pair| pair, self.clock)?;
        let anchors = increasing(&pairs, self.clock)?;
        if anchors.is_empty() {
            return self.windowed(left, right, lh, rh, work);
        }
        let (mut at_left, mut at_right) = (0usize, 0usize);
        for (l, r) in anchors {
            self.matched(left[l], right[r])?;
            if l > at_left || r > at_right {
                work.push((
                    copied(&left[at_left..l], self.clock)?,
                    copied(&right[at_right..r], self.clock)?,
                ));
            }
            (at_left, at_right) = (l + 1, r + 1);
        }
        if at_left < left.len() || at_right < right.len() {
            work.push((
                copied(&left[at_left..], self.clock)?,
                copied(&right[at_right..], self.clock)?,
            ));
        }
        Ok(())
    }

    /// A sequence too long for one LCS with no anchors (every item repeated,
    /// as in a long run of alike statements): an LCS of a window of
    /// [`MAX_LCS_ITEMS`] items a side from where the last window left off,
    /// the matches in the window's first half kept and the rest left for the
    /// next window. The window that reaches both ends is kept whole. Each
    /// window is one bounded LCS, with the clock asked between them.
    fn windowed(
        &mut self,
        left: &[usize],
        right: &[usize],
        lh: &[u64],
        rh: &[u64],
        work: &mut Work,
    ) -> Result<(), Fallback> {
        let (mut l, mut r) = (0usize, 0usize);
        loop {
            let (lw, rw) = (
                (left.len() - l).min(MAX_LCS_ITEMS),
                (right.len() - r).min(MAX_LCS_ITEMS),
            );
            if lw == 0 || rw == 0 {
                break;
            }
            let last = l + lw == left.len() && r + rw == right.len();
            let mut pairs = self.lcs(&lh[l..l + lw], &rh[r..r + rw])?;
            if !last {
                // Pairs increase on both sides, so the first half's are a
                // prefix.
                let half = pairs.partition_point(|&(i, j)| i < lw / 2 && j < rw / 2);
                pairs.truncate(half);
            }
            let (left_window, right_window) = (&left[l..l + lw], &right[r..r + rw]);
            if pairs.is_empty() && !last {
                // Nothing alike in the first halves: they're replaced. At
                // least one side is a whole window, so this moves on.
                let (hl, hr) = (lw / 2, rw / 2);
                self.replaced(&left_window[..hl], &right_window[..hr], work)?;
                (l, r) = (l + hl, r + hr);
                continue;
            }
            let (kl, kr) = self.keep(left_window, right_window, &pairs, work)?;
            (l, r) = (l + kl, r + kr);
            if last {
                break;
            }
        }
        self.replaced(&left[l..], &right[r..], work)
    }

    /// A run replaced by another: novel if either side is empty, compared
    /// child by child if it's lists paired one to one, else a region for
    /// the search.
    fn replaced(
        &mut self,
        left: &[usize],
        right: &[usize],
        work: &mut Work,
    ) -> Result<(), Fallback> {
        if left.is_empty() || right.is_empty() {
            self.novel(0, left)?;
            return self.novel(1, right);
        }
        let mut paired = left.len() == right.len();
        for (&l, &r) in left.iter().zip(right) {
            if !paired {
                break;
            }
            self.clock.tick(1)?;
            let key = self.sides[0].list_key(l);
            paired = key.is_some() && key == self.sides[1].list_key(r);
        }
        if !paired {
            self.regions.push(Region {
                left: copied(left, self.clock)?,
                right: copied(right, self.clock)?,
            });
            return Ok(());
        }
        for (&l, &r) in left.iter().zip(right) {
            for open in [true, false] {
                if let (Some(a), Some(b)) = (
                    self.sides[0].delimiter(l, open),
                    self.sides[1].delimiter(r, open),
                ) {
                    self.out.matched.push((a, b));
                }
            }
            work.push((
                copied(self.sides[0].children(l), self.clock)?,
                copied(self.sides[1].children(r), self.clock)?,
            ));
        }
        Ok(())
    }
}

/// The longest run of `pairs` (sorted by their first) whose seconds
/// increase too: patience sorting, `n log n`.
fn increasing(
    pairs: &[(usize, usize)],
    clock: &mut Clock<'_>,
) -> Result<Vec<(usize, usize)>, Fallback> {
    // tails[k]: index into `pairs` of the smallest second ending a run of
    // length k + 1; back[i]: the pair before `i` in its run.
    let mut tails: Vec<usize> = Vec::new();
    let mut back: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
    for (i, &(_, second)) in pairs.iter().enumerate() {
        clock.tick(1)?;
        let k = tails.partition_point(|&t| pairs[t].1 < second);
        back.push(k.checked_sub(1).map(|k| tails[k]));
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut run = Vec::with_capacity(tails.len());
    let mut at = tails.last().copied();
    while let Some(i) = at {
        clock.tick(1)?;
        run.push(pairs[i]);
        at = back[i];
    }
    run.reverse();
    Ok(run)
}

/// Matches `sides`' identical subtrees. The novel runs (one side empty)
/// are in the diff, unsorted; the regions left for the search are returned
/// with it.
pub(super) fn diff(
    sides: &[Lowered; 2],
    texts: [&str; 2],
    clock: &mut Clock<'_>,
) -> Result<(SyntaxDiff, Vec<Region>), Fallback> {
    let mut pass = PrePass {
        sides: [0, 1].map(|i| Side {
            lowered: &sides[i],
            text: texts[i],
        }),
        clock,
        out: SyntaxDiff::default(),
        regions: Vec::new(),
        scratch: Default::default(),
    };
    let mut work: Work = vec![(vec![sides[0].root], vec![sides[1].root])];
    while let Some((left, right)) = work.pop() {
        pass.clock.ask()?;
        pass.sequence(&left, &right, &mut work)?;
    }
    pass.clock.ask()?;
    Ok((pass.out, pass.regions))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn increasing_finds_the_longest_run() {
        let mut never = || false;
        let mut clock = Clock::new(&mut never);
        let pairs = [(0, 3), (1, 0), (2, 1), (3, 4), (4, 2), (5, 5)];
        assert_eq!(
            increasing(&pairs, &mut clock).unwrap(),
            [(1, 0), (2, 1), (4, 2), (5, 5)]
        );
        assert!(increasing(&[], &mut clock).unwrap().is_empty());
    }

    #[test]
    fn a_sequence_past_the_lcs_bound_is_anchored_and_still_matched() {
        // Thousands of top-level items, one changed in the middle, one
        // removed and one added: the anchors and the LCS between them find
        // the rest.
        let rust = fe_syntax::language_by_name("rust").unwrap();
        let items = MAX_LCS_ITEMS + 500;
        let left: String = (0..items).map(|i| format!("fn f{i}() {{}}\n")).collect();
        let right = left
            .replace("fn f1000() {}\n", "fn g1000() {}\n")
            .replace("fn f5() {}\n", "")
            .replace("fn f7() {}\n", "fn f7() {}\nfn h() {}\n");
        let diff = super::super::syntax_diff(
            rust,
            &left,
            &right,
            &super::super::Limits::default(),
            || false,
        )
        .unwrap();
        let novel = |side: usize, text: &str| -> Vec<String> {
            diff.novel[side]
                .iter()
                .map(|range| text[range.clone()].to_owned())
                .collect()
        };
        assert_eq!(novel(0, &left), ["fn", "f5", "(", ")", "{", "}", "f1000"]);
        assert_eq!(novel(1, &right), ["fn", "h", "(", ")", "{", "}", "g1000"]);
        // Six atoms a function, all of the rest matched.
        assert_eq!(diff.matched.len(), 6 * items - 7);
    }

    /// `count` alternating `a();` and `b();` statements in a function,
    /// starting with `a` or `b`, then `extra`.
    fn alternating(count: usize, first_b: bool, extra: &str) -> String {
        let body: String = (0..count)
            .map(|i| {
                if (i % 2 == 1) == first_b {
                    "    a();\n"
                } else {
                    "    b();\n"
                }
            })
            .collect();
        format!("fn f() {{\n{body}{extra}}}\n")
    }

    #[test]
    fn a_long_repeated_sequence_shifted_by_one_keeps_its_lcs() {
        // T880 F3: past the LCS bound with no item unique on either side
        // (every statement is `a();` or `b();`), and no common prefix or
        // suffix. One statement a side is novel; the rest match.
        let rust = fe_syntax::language_by_name("rust").unwrap();
        let items = MAX_LCS_ITEMS + 152;
        let left = alternating(items, false, "");
        // The first `a();` gone, one added at the end.
        let right = alternating(items - 1, true, "    a();\n");
        let diff = super::super::syntax_diff(
            rust,
            &left,
            &right,
            &super::super::Limits::default(),
            || false,
        )
        .unwrap();
        for (side, text) in [&left, &right].into_iter().enumerate() {
            let novel: String = diff.novel[side]
                .iter()
                .map(|range| &text[range.clone()])
                .collect();
            assert!(novel == "a();" || novel == "b();", "{side}: {novel:?}");
        }
        // Four atoms a statement and six for the function, all but one
        // statement a side matched.
        assert_eq!(diff.matched.len(), 4 * (items - 1) + 6);
    }

    #[test]
    fn the_clock_is_asked_inside_a_windowed_diff() {
        // T880 F2: the anchor scan, the windows and the copies ask as they
        // go, and stopping at any ask stops the pre-pass.
        let rust = fe_syntax::language_by_name("rust").unwrap();
        let items = 3 * MAX_LCS_ITEMS;
        let left = alternating(items, false, "");
        let right = alternating(items - 1, true, "    a();\n");
        let limits = super::super::Limits::default();
        let lower = |text: &str| {
            let tree = fe_syntax::parse_str(rust, text, || false).unwrap();
            super::super::syntax::lower(rust, &tree, text, &limits, &mut || false).unwrap()
        };
        let sides = [lower(&left), lower(&right)];
        let mut asks = 0;
        let mut count = || {
            asks += 1;
            false
        };
        let (found, _) = diff(&sides, [&left, &right], &mut Clock::new(&mut count)).unwrap();
        assert_eq!(found.matched.len(), 4 * (items - 1) + 6);
        // Each of the ~12k items is hashed, scanned and matched atom by atom.
        assert!(asks > 3 * items / super::super::ASK_EVERY, "{asks}");
        let total = asks;
        for stop_at in 1..=total {
            let mut asks = 0;
            let mut stop = || {
                asks += 1;
                asks >= stop_at
            };
            assert_eq!(
                diff(&sides, [&left, &right], &mut Clock::new(&mut stop)),
                Err(Fallback::OutOfTime),
                "{stop_at} of {total}"
            );
        }
    }

    #[test]
    fn the_clock_is_asked_inside_a_large_match() {
        // One work item, the root, matched whole: the atoms are listed with
        // the clock asked along the way, not only between work items.
        let rust = fe_syntax::language_by_name("rust").unwrap();
        let text: String = (0..3000).map(|i| format!("fn f{i}() {{}}\n")).collect();
        let tree = fe_syntax::parse_str(rust, &text, || false).unwrap();
        let limits = super::super::Limits::default();
        let lowered = || super::super::syntax::lower(rust, &tree, &text, &limits, &mut || false);
        let sides = [lowered().unwrap(), lowered().unwrap()];
        let mut asks = 0;
        let mut count = || {
            asks += 1;
            false
        };
        let (found, regions) = diff(&sides, [&text, &text], &mut Clock::new(&mut count)).unwrap();
        assert!(found.novel.iter().all(Vec::is_empty));
        assert!(regions.is_empty());
        // 3000 × 6 atoms a side, listed once each: past 8 × ASK_EVERY.
        assert!(asks > 8, "{asks}");
        // And the last of them stops it.
        let total = asks;
        let mut asks = 0;
        let mut stop_last = || {
            asks += 1;
            asks == total
        };
        assert_eq!(
            diff(&sides, [&text, &text], &mut Clock::new(&mut stop_last)),
            Err(Fallback::OutOfTime)
        );
    }
}
