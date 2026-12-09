//! The unchanged pre-pass: subtrees equal on both sides matched whole, by
//! their structural hashes.
//!
//! At each level the common prefix and suffix of the children are matched,
//! then the rest by an LCS of hashes (imara-diff's Myers: Histogram rescans
//! the region per hunk, quadratic on interleaved changes). In each replaced
//! run, lists paired one to one with the same kind and delimiters are
//! compared child by child. Otherwise the run is opened up: the side with
//! more atoms (both, when even) has its lists replaced by their delimiters
//! and children, and the run is diffed again, so code wrapped in a new
//! block on one side lines up with the other side's code. What can't be
//! opened further is novel.
//!
//! Work is a stack of sequence pairs, not recursion, so a deep tree can't
//! overflow the stack.
//!
//! Every step is bounded or interruptible: the clock is asked every
//! [`ASK_EVERY`] units of work (an item hashed, an atom listed, an anchor
//! placed) and once more at the end. The one step that can't ask, a Myers
//! LCS, is only run on at most [`MAX_LCS_ITEMS`] items a side; a longer
//! sequence is first cut at the items that are unique on both sides (as
//! patience diff does), and between those anchors diffed again.

use imara_diff::{Algorithm, Diff, InternedInput};

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use super::{
    Fallback, SyntaxDiff,
    syntax::{Lowered, Shape},
};

/// Units of work between asks of the clock.
const ASK_EVERY: usize = 4096;

/// The most items a side a Myers LCS is run on. Myers' work is at most
/// `(n + m) * d` steps, `d <= n + m`, so about 16 million here, a few
/// milliseconds.
const MAX_LCS_ITEMS: usize = 2048;

/// One element of a sequence being diffed: a subtree, or the delimiter of a
/// list that was opened up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Node(usize),
    Open(usize),
    Close(usize),
}

type Work = Vec<(Vec<Item>, Vec<Item>)>;

/// The `out_of_time` closure, asked as work is done.
struct Clock<'a> {
    out_of_time: &'a mut dyn FnMut() -> bool,
    work: usize,
}

impl Clock<'_> {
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

    fn hash(&self, item: Item) -> u64 {
        match item {
            Item::Node(id) => self.lowered.nodes[id].hash,
            Item::Open(id) | Item::Close(id) => {
                let open = matches!(item, Item::Open(_));
                let mut hasher = DefaultHasher::new();
                2u8.hash(&mut hasher);
                open.hash(&mut hasher);
                if let Some(range) = self.delimiter(id, open) {
                    self.text[range].hash(&mut hasher);
                }
                hasher.finish()
            }
        }
    }

    fn hashes(&self, items: &[Item], clock: &mut Clock<'_>) -> Result<Vec<u64>, Fallback> {
        clock.tick(items.len())?;
        Ok(items.iter().map(|&item| self.hash(item)).collect())
    }

    fn size(&self, item: Item) -> u64 {
        match item {
            Item::Node(id) => u64::from(self.lowered.nodes[id].size),
            Item::Open(_) | Item::Close(_) => 1,
        }
    }

    /// The kind and delimiter texts of a list, if `item` is one.
    fn list_key(&self, item: Item) -> Option<(u16, Option<&str>, Option<&str>)> {
        let Item::Node(id) = item else { return None };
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

    /// `items` with each list replaced by its delimiters and children:
    /// `None` if none of them is a list.
    fn open_up(&self, items: &[Item]) -> Option<Vec<Item>> {
        let mut out = Vec::with_capacity(items.len());
        let mut opened = false;
        for &item in items {
            match item {
                Item::Node(id) if matches!(self.lowered.nodes[id].shape, Shape::List { .. }) => {
                    opened = true;
                    if self.delimiter(id, true).is_some() {
                        out.push(Item::Open(id));
                    }
                    out.extend(self.children(id).iter().map(|&child| Item::Node(child)));
                    if self.delimiter(id, false).is_some() {
                        out.push(Item::Close(id));
                    }
                }
                _ => out.push(item),
            }
        }
        opened.then_some(out)
    }

    /// The byte ranges of the atoms and delimiters in `item`, in order.
    fn atoms(
        &self,
        item: Item,
        out: &mut Vec<Range<usize>>,
        clock: &mut Clock<'_>,
    ) -> Result<(), Fallback> {
        let mut stack = vec![item];
        while let Some(item) = stack.pop() {
            clock.tick(1)?;
            match item {
                Item::Open(id) | Item::Close(id) => {
                    out.extend(self.delimiter(id, matches!(item, Item::Open(_))));
                }
                Item::Node(id) => match &self.lowered.nodes[id].shape {
                    Shape::Atom { bytes, .. } => out.push(bytes.clone()),
                    Shape::List {
                        open,
                        children,
                        close,
                    } => {
                        // Pushed in reverse, so popped in order.
                        if close.is_some() {
                            stack.push(Item::Close(id));
                        }
                        stack.extend(children.iter().rev().map(|&child| Item::Node(child)));
                        if open.is_some() {
                            stack.push(Item::Open(id));
                        }
                    }
                },
            }
        }
        Ok(())
    }
}

struct PrePass<'a> {
    sides: [Side<'a>; 2],
    clock: Clock<'a>,
    out: SyntaxDiff,
    /// Scratch for [`Self::matched`].
    scratch: [Vec<Range<usize>>; 2],
}

impl PrePass<'_> {
    /// Matches two items with equal hashes, atom by atom.
    fn matched(&mut self, left: Item, right: Item) -> Result<(), Fallback> {
        let [l, r] = &mut self.scratch;
        l.clear();
        r.clear();
        self.sides[0].atoms(left, l, &mut self.clock)?;
        self.sides[1].atoms(right, r, &mut self.clock)?;
        let common = l.len().min(r.len());
        self.out
            .matched
            .extend(l.drain(..common).zip(r.drain(..common)));
        // Only on a hash collision.
        self.out.novel[0].append(l);
        self.out.novel[1].append(r);
        Ok(())
    }

    fn novel(&mut self, side: usize, items: &[Item]) -> Result<(), Fallback> {
        for &item in items {
            self.sides[side].atoms(item, &mut self.out.novel[side], &mut self.clock)?;
        }
        Ok(())
    }

    /// Diffs one pair of sequences, pushing the pairs left to diff on
    /// `work`.
    fn sequence(&mut self, left: &[Item], right: &[Item], work: &mut Work) -> Result<(), Fallback> {
        let lh = self.sides[0].hashes(left, &mut self.clock)?;
        let rh = self.sides[1].hashes(right, &mut self.clock)?;
        let limit = lh.len().min(rh.len());
        let prefix = (0..limit).take_while(|&i| lh[i] == rh[i]).count();
        let suffix = (0..limit - prefix)
            .take_while(|&i| lh[lh.len() - 1 - i] == rh[rh.len() - 1 - i])
            .count();
        for i in 0..prefix {
            self.matched(left[i], right[i])?;
        }
        for i in 0..suffix {
            self.matched(left[left.len() - 1 - i], right[right.len() - 1 - i])?;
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
        let mut input = InternedInput::default();
        input.update_before(lh.iter().copied());
        input.update_after(rh.iter().copied());
        let diff = Diff::compute(Algorithm::Myers, &input);
        self.clock.ask()?;
        let (mut at_left, mut at_right) = (0usize, 0usize);
        for hunk in diff.hunks() {
            let (before, after) = (
                hunk.before.start as usize..hunk.before.end as usize,
                hunk.after.start as usize..hunk.after.end as usize,
            );
            // What's between hunks is equal.
            for (l, r) in (at_left..before.start).zip(at_right..after.start) {
                self.matched(left[l], right[r])?;
            }
            self.replaced(&left[before.clone()], &right[after.clone()], work)?;
            (at_left, at_right) = (before.end, after.end);
        }
        for (l, r) in (at_left..left.len()).zip(at_right..right.len()) {
            self.matched(left[l], right[r])?;
        }
        Ok(())
    }

    /// A sequence too long for one LCS: the items unique to one place on
    /// each side are matched, the longest run of them in the same order on
    /// both, and the stretches between them diffed again. With none, the
    /// whole is a replaced run.
    fn anchored(
        &mut self,
        left: &[Item],
        right: &[Item],
        lh: &[u64],
        rh: &[u64],
        work: &mut Work,
    ) -> Result<(), Fallback> {
        // Per hash: how often on each side, and where last.
        let mut seen: HashMap<u64, [(u32, usize); 2]> = HashMap::new();
        for (side, hashes) in [lh, rh].into_iter().enumerate() {
            self.clock.tick(hashes.len())?;
            for (at, &hash) in hashes.iter().enumerate() {
                let entry = &mut seen.entry(hash).or_default()[side];
                entry.0 += 1;
                entry.1 = at;
            }
        }
        // Unique on both sides, in left order: (left, right).
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        self.clock.tick(lh.len())?;
        for &hash in lh {
            if let Some(&[(1, l), (1, r)]) = seen.get(&hash) {
                pairs.push((l, r));
            }
        }
        pairs.sort_unstable();
        let anchors = increasing(&pairs, &mut self.clock)?;
        if anchors.is_empty() {
            return self.replaced(left, right, work);
        }
        let (mut at_left, mut at_right) = (0usize, 0usize);
        for (l, r) in anchors {
            self.matched(left[l], right[r])?;
            if l > at_left || r > at_right {
                work.push((left[at_left..l].to_vec(), right[at_right..r].to_vec()));
            }
            (at_left, at_right) = (l + 1, r + 1);
        }
        if at_left < left.len() || at_right < right.len() {
            work.push((left[at_left..].to_vec(), right[at_right..].to_vec()));
        }
        Ok(())
    }

    /// A run replaced by another: novel if either side is empty, compared
    /// child by child if it's lists paired one to one, else opened up.
    fn replaced(&mut self, left: &[Item], right: &[Item], work: &mut Work) -> Result<(), Fallback> {
        if left.is_empty() || right.is_empty() {
            self.novel(0, left)?;
            return self.novel(1, right);
        }
        self.clock.tick(left.len() + right.len())?;
        let paired = left.len() == right.len()
            && left.iter().zip(right).all(|(&l, &r)| {
                let key = self.sides[0].list_key(l);
                key.is_some() && key == self.sides[1].list_key(r)
            });
        if paired {
            for (&l, &r) in left.iter().zip(right) {
                let (Item::Node(l), Item::Node(r)) = (l, r) else {
                    unreachable!("list_key is only Some for a node");
                };
                for open in [true, false] {
                    if let (Some(a), Some(b)) = (
                        self.sides[0].delimiter(l, open),
                        self.sides[1].delimiter(r, open),
                    ) {
                        self.out.matched.push((a, b));
                    }
                }
                let wrap = |side: &Side<'_>, id| {
                    side.children(id)
                        .iter()
                        .map(|&child| Item::Node(child))
                        .collect()
                };
                work.push((wrap(&self.sides[0], l), wrap(&self.sides[1], r)));
            }
            return Ok(());
        }
        let size = |side: &Side<'_>, items: &[Item]| -> u64 {
            items.iter().map(|&item| side.size(item)).sum()
        };
        let (left_size, right_size) = (size(&self.sides[0], left), size(&self.sides[1], right));
        // The bigger side may wrap the smaller: open it up first.
        let (mut new_left, mut new_right) = (None, None);
        if left_size >= right_size {
            new_left = self.sides[0].open_up(left);
        }
        if right_size >= left_size {
            new_right = self.sides[1].open_up(right);
        }
        if new_left.is_none() && new_right.is_none() {
            new_left = self.sides[0].open_up(left);
            new_right = self.sides[1].open_up(right);
        }
        if new_left.is_none() && new_right.is_none() {
            // Atoms both sides, with no equal pair.
            self.novel(0, left)?;
            return self.novel(1, right);
        }
        work.push((
            new_left.unwrap_or_else(|| left.to_vec()),
            new_right.unwrap_or_else(|| right.to_vec()),
        ));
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
    clock.tick(pairs.len())?;
    for (i, &(_, second)) in pairs.iter().enumerate() {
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
        run.push(pairs[i]);
        at = back[i];
    }
    run.reverse();
    Ok(run)
}

/// Matches `sides`' identical subtrees; the rest is novel.
pub(crate) fn diff(
    sides: &[Lowered; 2],
    texts: [&str; 2],
    out_of_time: &mut impl FnMut() -> bool,
) -> Result<SyntaxDiff, Fallback> {
    let mut pass = PrePass {
        sides: [0, 1].map(|i| Side {
            lowered: &sides[i],
            text: texts[i],
        }),
        clock: Clock {
            out_of_time,
            work: 0,
        },
        out: SyntaxDiff::default(),
        scratch: Default::default(),
    };
    let mut work = vec![(
        vec![Item::Node(sides[0].root)],
        vec![Item::Node(sides[1].root)],
    )];
    while let Some((left, right)) = work.pop() {
        pass.clock.ask()?;
        pass.sequence(&left, &right, &mut work)?;
    }
    let PrePass {
        mut out, mut clock, ..
    } = pass;
    for novel in &mut out.novel {
        novel.sort_unstable_by_key(|range| range.start);
        clock.ask()?;
    }
    out.matched.sort_unstable_by_key(|(left, _)| left.start);
    // Asked after the last of the work, so a diff that ran out of time is
    // never returned.
    clock.ask()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn increasing_finds_the_longest_run() {
        let mut never = || false;
        let mut clock = Clock {
            out_of_time: &mut never,
            work: 0,
        };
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
        let found = diff(&sides, [&text, &text], &mut count).unwrap();
        assert!(found.novel.iter().all(Vec::is_empty));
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
            diff(&sides, [&text, &text], &mut stop_last),
            Err(Fallback::OutOfTime)
        );
    }
}
