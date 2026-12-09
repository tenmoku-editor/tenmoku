//! The operational transform over [`ChangeSet`]s.
//!
//! Each changeset is read as a walk over the text it applies to: keep so
//! many bytes, insert a string, delete so many bytes, with a replacement a
//! deletion plus an insertion at its start. Two walks over one text are
//! stepped side by side, and each step writes what the other side has to do
//! to reach the same text. Insertions never split, and every other step stops
//! only at an edit boundary of one side, so offsets stay on char boundaries.

use std::{ops::Range, sync::Arc};

use crate::ChangeSet;

/// Transforms `a` and `b`, two changesets to one text, past each other:
/// `a'` applies after `b`, and `b'` after `a`, and both orders give the same
/// text (TP1). Where both insert at one offset, `a`'s text goes first, to the
/// left, so `a` is the change the authority applied first. Text one side
/// inserts inside a range the other deletes survives, and bytes both delete
/// are deleted once.
pub fn transform(a: &ChangeSet, b: &ChangeSet) -> (ChangeSet, ChangeSet) {
    let (mut a_ops, mut b_ops) = (Ops::new(a), Ops::new(b));
    let (mut a_after_b, mut b_after_a) = (Builder::default(), Builder::default());
    loop {
        let (x, y) = match (a_ops.peek(), b_ops.peek()) {
            (None, None) => break,
            (Some(Op::Insert(text)), _) => {
                a_after_b.insert(text);
                b_after_a.retain(text.len());
                a_ops.advance(text.len());
                continue;
            }
            (_, Some(Op::Insert(text))) => {
                a_after_b.retain(text.len());
                b_after_a.insert(text);
                b_ops.advance(text.len());
                continue;
            }
            // Past one side's last edit it keeps everything.
            (x, y) => (
                x.unwrap_or(Op::Retain(usize::MAX)),
                y.unwrap_or(Op::Retain(usize::MAX)),
            ),
        };
        let n = x.len().min(y.len());
        match (x, y) {
            (Op::Retain(_), Op::Retain(_)) => {
                a_after_b.retain(n);
                b_after_a.retain(n);
            }
            // `b` has deleted these bytes, and so has `a`.
            (Op::Delete(_), Op::Delete(_)) => {}
            (Op::Delete(_), _) => a_after_b.delete(n),
            (_, Op::Delete(_)) => b_after_a.delete(n),
            (Op::Insert(_), _) | (_, Op::Insert(_)) => unreachable!("insertions are taken first"),
        }
        a_ops.advance(n);
        b_ops.advance(n);
    }
    (a_after_b.finish(), b_after_a.finish())
}

/// Moves `a` across `seq`, changesets that apply one after another to the
/// text `a` applies to, transforming it past each in turn, with `a` first at
/// each step. Returns `a` as it applies after all of `seq`, and `seq` as it
/// applies after `a`.
pub fn transform_seq(a: &ChangeSet, seq: &[ChangeSet]) -> (ChangeSet, Vec<ChangeSet>) {
    let mut a = a.clone();
    let seq = (seq.iter())
        .map(|b| {
            let (a_after, b_after) = transform(&a, b);
            a = a_after;
            b_after
        })
        .collect();
    (a, seq)
}

#[derive(Copy, Clone)]
enum Op<'a> {
    Retain(usize),
    Insert(&'a str),
    Delete(usize),
}

impl Op<'_> {
    fn len(self) -> usize {
        match self {
            Op::Retain(n) | Op::Delete(n) => n,
            Op::Insert(text) => text.len(),
        }
    }
}

/// A changeset's walk, one step at a time, with the current step taken in
/// parts.
struct Ops<'a> {
    edits: std::slice::Iter<'a, (Range<usize>, Arc<str>)>,
    /// Steps left of the current edit, backwards, and how far into the first
    /// of them the walk is.
    steps: Vec<Op<'a>>,
    taken: usize,
    /// The offset in the text where the last edit ended.
    at: usize,
}

impl<'a> Ops<'a> {
    fn new(change: &'a ChangeSet) -> Self {
        Self {
            edits: change.edits().iter(),
            steps: Vec::new(),
            taken: 0,
            at: 0,
        }
    }

    fn peek(&mut self) -> Option<Op<'a>> {
        while self.steps.is_empty() {
            let (range, text) = self.edits.next()?;
            if !range.is_empty() {
                self.steps.push(Op::Delete(range.len()));
            }
            if !text.is_empty() {
                self.steps.push(Op::Insert(text));
            }
            if range.start > self.at {
                self.steps.push(Op::Retain(range.start - self.at));
            }
            self.at = range.end;
        }
        let step = *self.steps.last()?;
        Some(match step {
            Op::Retain(n) => Op::Retain(n - self.taken),
            Op::Delete(n) => Op::Delete(n - self.taken),
            Op::Insert(_) => step,
        })
    }

    /// Takes `n` bytes of the current step, which has at least that many.
    /// Past the last edit, the walk keeps going, so this does nothing.
    fn advance(&mut self, n: usize) {
        let Some(step) = self.steps.last() else {
            return;
        };
        self.taken += n;
        if self.taken == step.len() {
            self.steps.pop();
            self.taken = 0;
        }
    }
}

/// Builds a changeset from a walk over the text it applies to.
#[derive(Default)]
struct Builder {
    edits: Vec<(Range<usize>, Arc<str>)>,
    /// The offset the walk has reached.
    at: usize,
    /// The edit being built: what it replaces, and its text so far.
    open: Option<(Range<usize>, String)>,
}

impl Builder {
    fn retain(&mut self, n: usize) {
        if let Some((range, text)) = self.open.take() {
            self.edits.push((range, text.into()));
        }
        self.at += n;
    }

    fn insert(&mut self, text: &str) {
        self.open().1.push_str(text);
    }

    fn delete(&mut self, n: usize) {
        self.open().0.end += n;
        self.at += n;
    }

    fn open(&mut self) -> &mut (Range<usize>, String) {
        let at = self.at;
        self.open.get_or_insert_with(|| (at..at, String::new()))
    }

    fn finish(mut self) -> ChangeSet {
        self.retain(0);
        ChangeSet::new(self.edits)
    }
}
