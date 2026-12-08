//! `vim.undo` and `vim.redo`, and the carets they restore.
//!
//! `fe_buffer` undoes text, not carets. So for every transaction fe-vim
//! produces, [`Carets`] keeps the carets just before it, as (row, byte
//! column) pairs rather than anchors: an anchor inside text that `dd`
//! deleted collapses, while nvim's redo goes back to the old row and column.
//! Undo and redo both put the carets back where they were before the change,
//! as nvim does, unless the command noted where redo goes apart
//! ([`Carets::record_redo`]: `:m` and `:t`, whose redo nvim puts elsewhere).
//! Like nvim, each caret is taken where the change begins: an
//! operator's at the start of what it acts on (for whole rows, the first
//! row at the caret's column), and an insert session's where typing starts
//! (`o` and `O`: where the caret was). The others' (`J r ~ p P`) begin at
//! the caret.
//!
//! The marks come back too: see [`undo_marks`].

mod undo_marks;

use std::collections::{HashMap, VecDeque};

use fe_buffer::{
    Buffer, BufferEvent, EditKind, Origin, ResolvedSelection, Subscription, TransactionId,
    UndoNode, UndoTree,
};
use fe_command::{Actor, CommandError, Dispatched, Effect};
use fe_editor::{EditorModel, commands::origin};
use fe_text::Text;

use crate::{CountArgs, VimTarget, motion::Cursor};

pub(crate) use undo_marks::{Moves, Saved, after, before};

/// How many transactions [`Carets`] remembers.
pub(crate) const KEPT: usize = 1000;

/// The carets before each of the last [`KEPT`] transactions fe-vim produced.
#[derive(Clone, Debug, Default)]
pub(crate) struct Carets {
    entries: VecDeque<(TransactionId, Vec<(u32, usize)>)>,
    /// Where redo puts the carets, for the transactions that noted it apart
    /// from `entries`' (in the text after them), at most [`KEPT`].
    redos: VecDeque<(TransactionId, Vec<(u32, usize)>)>,
    /// An insert session's, held apart until its transaction closes: one
    /// that changed nothing isn't kept, and mustn't push a real one out.
    pending: Option<Pending>,
}

/// A transaction's carets, held until it closes.
pub(crate) type Pending = (TransactionId, Vec<(u32, usize)>);

impl Carets {
    /// Notes `carets` as those before `id`, unless `id` already has some: a
    /// transaction is recorded by its first command (inside `.`'s, the first
    /// command it replays).
    pub(crate) fn record(&mut self, id: TransactionId, carets: Vec<(u32, usize)>) {
        if self.get(id).is_some() {
            return;
        }
        if self.entries.len() == KEPT {
            self.entries.pop_front();
        }
        self.entries.push_back((id, carets));
    }

    /// Notes `carets` for the open transaction `id`, to be kept by
    /// [`Carets::close`] if it changes anything.
    pub(crate) fn record_pending(&mut self, id: TransactionId, carets: Vec<(u32, usize)>) {
        let noted = self.pending.as_ref().is_some_and(|(at, _)| *at == id);
        if !noted && self.get(id).is_none() {
            self.pending = Some((id, carets));
        }
    }

    /// The pending transaction closed as `kept`: `None` if it changed
    /// nothing, and `fe_buffer` dropped it.
    pub(crate) fn close(&mut self, kept: Option<TransactionId>) {
        if let Some((id, carets)) = self.pending.take()
            && kept == Some(id)
        {
            self.record(id, carets);
        }
    }

    /// Lets go of the pending record, for a session a clone is still ending
    /// (see `insert::Closing`): a newer session may note its own meanwhile.
    pub(crate) fn take_pending(&mut self) -> Option<Pending> {
        self.pending.take()
    }

    /// A [`Carets::take_pending`] record's transaction was published as
    /// `kept`. It holds the carets before the transaction's first command,
    /// so it replaces what commands that joined the transaction noted
    /// meanwhile, wherever that is: `kept` is `None` when the transaction
    /// changed nothing, but also when a newer session or edit held it open
    /// across the publication, and that one may have closed or noted since.
    pub(crate) fn settle(&mut self, pending: Option<Pending>, kept: Option<TransactionId>) {
        let Some((id, carets)) = pending else {
            return;
        };
        if let Some(entry) = self.entries.iter_mut().rev().find(|(at, _)| *at == id) {
            entry.1 = carets;
        } else if let Some((at, noted)) = &mut self.pending
            && *at == id
        {
            *noted = carets;
        } else if kept == Some(id) {
            self.record(id, carets);
        }
    }

    /// Notes `carets`, in the text right after `id`, as where redo puts
    /// them, rather than where they were before it.
    pub(crate) fn record_redo(&mut self, id: TransactionId, carets: Vec<(u32, usize)>) {
        if self.redos.len() == KEPT {
            self.redos.pop_front();
        }
        self.redos.push_back((id, carets));
    }

    /// Where redoing `id` puts the carets: as noted apart, or where undoing
    /// it does.
    pub(crate) fn get_redo(&self, id: TransactionId) -> Option<&[(u32, usize)]> {
        let noted = self.redos.iter().rev().find(|(at, _)| *at == id);
        noted
            .map(|(_, carets)| carets.as_slice())
            .or_else(|| self.get(id))
    }

    pub(crate) fn get(&self, id: TransactionId) -> Option<&[(u32, usize)]> {
        self.entries
            .iter()
            .rev()
            .find(|(at, _)| *at == id)
            .map(|(_, carets)| carets.as_slice())
    }

    /// The oldest transaction noted, and its carets.
    #[cfg(test)]
    pub(crate) fn oldest(&self) -> Option<&(TransactionId, Vec<(u32, usize)>)> {
        self.entries.front()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// `offset` as a row and a byte column.
pub(crate) fn pair(text: &Text, offset: usize) -> (u32, usize) {
    let point = text.offset_to_point(offset);
    (point.row, point.column as usize)
}

/// Every caret's head as a row and a byte column.
pub(crate) fn pairs(model: &EditorModel) -> Vec<(u32, usize)> {
    let text = model.text();
    model
        .selections()
        .iter()
        .map(|selection| pair(text, selection.head()))
        .collect()
}

/// A caret at `column` on `row` of `text`, made a normal-mode caret, as a
/// pair: nvim remembers a real position, clamped to the row it was on.
pub(crate) fn caret_on_row(text: &Text, row: u32, column: usize) -> (u32, usize) {
    pair(text, clamped(text, (row, column)))
}

/// The normal-mode caret for a recorded pair: the row clamped to the last,
/// the column to that row's last grapheme.
fn clamped(text: &Text, (row, column): (u32, usize)) -> usize {
    let row = row.min(text.row_count() - 1);
    let column = column.min(text.row_len(row) as usize);
    Cursor::at(text, text.row_start(row) + column).offset()
}

/// `vim.undo`, or `vim.redo` if `redo`: `count` steps of the model's own
/// history for `actor`'s origin, stopping when there's nothing left.
pub(crate) fn undo(
    target: &mut VimTarget<'_>,
    actor: &Actor,
    args: CountArgs,
    redo: bool,
) -> Result<Dispatched<TransactionId>, CommandError> {
    let count = args.count.unwrap_or(1).max(1);
    steps(target, actor, count, redo)
}

/// `count` steps of `u` (or `<C-r>` if `redo`). A conflict part way (a
/// change another origin's edits have since overwritten) stops there and
/// fails; running out of history fails too.
fn steps(
    target: &mut VimTarget<'_>,
    actor: &Actor,
    count: u32,
    redo: bool,
) -> Result<Dispatched<TransactionId>, CommandError> {
    let VimTarget { model, state, .. } = target;
    crate::insert::adopt_closing(state);
    let origin = origin(actor);
    let tree = model.buffer().undo_tree(&origin);
    let mut place = Place::now(state, &origin, &model.buffer(), &tree);
    let mut reverted = Vec::new();
    let mut conflicted = false;
    for _ in 0..count {
        let outgoing = undo_marks::outgoing(state, model);
        let (step, _) = model.run_as(origin.clone(), |model| match redo {
            true => model.redo(),
            false => model.undo(),
        });
        match step {
            Ok(Some(id)) => {
                undo_marks::reverted(state, id, outgoing);
                place.stepped(&tree, id, !redo);
                reverted.push(id);
            }
            Ok(None) => break,
            // A conflict after some steps stops there, failing.
            Err(_) if !reverted.is_empty() => {
                conflicted = true;
                break;
            }
            Err(error) => return Err(CommandError::new(error.to_string())),
        }
    }
    place.keep(state, &origin, &mut model.buffer_mut());
    // Running out of history, even part way, fails as in nvim.
    let ran_out = !conflicted && reverted.len() < count as usize;
    state.failed |= conflicted || ran_out;
    let Some(&last) = reverted.last() else {
        // Even with nothing to take back, `j` and `k` aim for the caret's
        // own column after, as in nvim.
        state.goals = None;
        return Ok(Dispatched::new(Effect::Nothing));
    };
    land(model, state, last, redo);
    Ok(Dispatched::new(Effect::Changed).with_transactions(reverted))
}

/// Puts the carets where nvim's undo (or redo, if `redo`) of `last` leaves
/// them: before it, or where its redo was noted to go; without a record,
/// where the model put them, made normal-mode carets.
fn land(model: &mut EditorModel, state: &mut crate::VimState, last: TransactionId, redo: bool) {
    let text = model.text().clone();
    let record = match redo {
        true => state.carets.get_redo(last),
        false => state.carets.get(last),
    };
    let carets: Vec<usize> = match record {
        Some(pairs) => pairs.iter().map(|&pair| clamped(&text, pair)).collect(),
        None => model
            .selections()
            .iter()
            .map(|selection| Cursor::at(&text, selection.head()).offset())
            .collect(),
    };
    model.set_selections(carets.into_iter().map(|offset| ResolvedSelection {
        range: offset..offset,
        reversed: false,
    }));
    state.goals = None;
}

/// The display column each caret keeps through `j` and `k` (Vim's
/// `curswant`): the one a vertical motion left, or its own.
fn kept_goals(model: &mut EditorModel, state: &crate::VimState) -> Vec<Option<usize>> {
    model.sync_display();
    let text = model.text().clone();
    let before = model.selections();
    let goals = crate::motion::valid_goals(state, model.snapshot().version(), &before);
    let tab = model.tab_size().max(1);
    (before.iter().enumerate())
        .map(|(ix, selection)| {
            goals.and_then(|(_, goals)| goals[ix].1).or_else(|| {
                let row = text.offset_to_point(selection.head()).row;
                Cursor::at(&text, selection.head()).vertical(row, None, tab)
            })
        })
        .collect()
}

/// How [`travel`] measures the way through the undo tree (`:help
/// undo-branches`, `:help :earlier`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Measure {
    /// By change number: `g-`, `g+`, `:earlier {N}` and `:later {N}`.
    Changes,
    /// By the second each change was made in: `:earlier {N}s` and the
    /// other units.
    Seconds,
    /// By file write: `:earlier {N}f` and `:later {N}f`.
    Writes,
}

/// A state of the undo tree to go to, by its change number (0 before the
/// first), and the child redo takes from there, if the walk picks one: the
/// change a step back by time or write went to before.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Goal {
    pub(crate) state: u64,
    pub(crate) redo: Option<u64>,
}

/// What nvim keeps of where the history is that fe-buffer doesn't, for
/// [`travel`], for each origin's tree apart (each has change numbers of its
/// own), and the buffer's events since fe-vim last looked, which tell it of
/// an undo or redo taken outside it (the editor's Undo).
#[derive(Clone, Debug, Default)]
pub(crate) struct UndoKept {
    by_origin: HashMap<Origin, Kept>,
    watch: Watch,
}

/// The buffer's events, once fe-vim has stepped through its history.
#[derive(Default)]
struct Watch(Option<Subscription>);

/// A copy can't share the events, so it watches nothing, and forgets the
/// writes kept at its first look ([`UndoKept::note`]).
impl Clone for Watch {
    fn clone(&self) -> Self {
        Self(None)
    }
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Watch(on)"
        } else {
            "Watch(off)"
        })
    }
}

impl UndoKept {
    /// Takes the buffer's events since the last look: an undo or redo of an
    /// origin's history that fe-vim didn't take itself forgets the write
    /// kept for it, even if it came back to the same state. Watching
    /// nothing, it forgets every write kept.
    pub(crate) fn note(&mut self) {
        let Some(watch) = &self.watch.0 else {
            for kept in self.by_origin.values_mut() {
                kept.write = None;
            }
            return;
        };
        for event in watch.drain() {
            if let BufferEvent::Edited {
                origin,
                kind: EditKind::Undo | EditKind::Redo,
                ..
            } = event
                && let Some(kept) = self.by_origin.get_mut(&origin)
            {
                kept.write = None;
            }
        }
    }

    /// Keeps `kept` for `origin` once fe-vim's own steps through `buffer`
    /// are over: their events aren't another's.
    fn set(&mut self, origin: &Origin, kept: Kept, buffer: &mut Buffer) {
        match &self.watch.0 {
            Some(watch) => drop(watch.drain()),
            None => self.watch.0 = Some(buffer.subscribe()),
        }
        self.by_origin.insert(origin.clone(), kept);
    }
}

/// [`UndoKept`]'s for one origin.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct Kept {
    /// The second steps by time count from, while
    /// `fe_buffer::Buffer::history_revision` is the first: any change, undo
    /// or redo since (or a new redo branch) forgets it.
    time: Option<(u64, u64)>,
    /// The write steps by write count from, with the newest write, the
    /// state and the last change number then: a save since forgets it, and
    /// so does an undo or redo outside fe-vim ([`UndoKept::note`]), but not
    /// new changes (nvim's changes don't move it), so it holds while the
    /// current state is the one kept or below it through changes made
    /// since.
    write: Option<KeptWrite>,
}

/// [`Kept::write`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct KeptWrite {
    newest: u64,
    write: u64,
    state: u64,
    last: u64,
}

impl KeptWrite {
    /// Whether it still holds for `tree`, whose newest write is `newest`.
    fn holds(&self, tree: &UndoTree, newest: u64) -> bool {
        if newest != self.newest {
            return false;
        }
        // Up from the current state through changes made since.
        let mut at = tree.current;
        while at != self.state {
            match tree.node(at) {
                Some(node) if node.seq > self.last => at = node.parent,
                _ => return false,
            }
        }
        true
    }
}

/// Where the history is, as [`travel`] counts from it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    /// The current state's change number ([`fe_buffer::UndoTree::current`]).
    state: u64,
    /// The second it counts from: the second the change last undone or
    /// redone was made in; or, with a change made since, the second after
    /// the one it was made in.
    time: u64,
    /// The write it counts from: the newest write, unless an undo or redo
    /// stepped over a saved state since. Redoing to a saved state counts
    /// from that state's newest write, undoing it from the write before.
    write: u64,
    /// The newest write's number, 0 for none.
    newest_write: u64,
    /// The last change number made ([`fe_buffer::UndoTree::last`]).
    last: u64,
}

/// The second a change was made in.
fn second(node: &UndoNode) -> u64 {
    node.at_unix_ms / 1000
}

impl Place {
    /// Where the history of `tree` is now, with what `state` kept of it.
    fn now(state: &mut crate::VimState, origin: &Origin, buffer: &Buffer, tree: &UndoTree) -> Self {
        state.undo_kept.note();
        let kept = (state.undo_kept.by_origin.get(origin).copied()).unwrap_or_default();
        let newest_write = (tree.nodes.iter())
            .flat_map(|node| node.saves.iter())
            .chain(&tree.root_saves)
            .copied()
            .chain(
                buffer
                    .history_writes(|_| true)
                    .last()
                    .map(|write| write.number),
            )
            .max()
            .unwrap_or(0);
        let revision = buffer.history_revision();
        let time = match kept.time {
            Some((at, time)) if at == revision => time,
            // Untold (a change since, or a step taken outside fe-vim): as
            // nvim has it after a change, or after the undo that left a
            // redo.
            _ => match (
                tree.redo.and_then(|seq| tree.node(seq)),
                tree.node(tree.current),
            ) {
                (Some(undone), _) => second(undone),
                (None, Some(current)) => second(current) + 1,
                (None, None) => 0,
            },
        };
        let write = match kept.write {
            Some(kept) if kept.holds(tree, newest_write) => kept.write,
            // A save since, or an undo or redo outside fe-vim: the newest.
            _ => newest_write,
        };
        Self {
            state: tree.current,
            time,
            write,
            newest_write,
            last: tree.last,
        }
    }

    /// An undo (or a redo, if not `undo`) just took the transaction `id`
    /// of `tree`'s origin back (or made it again).
    fn stepped(&mut self, tree: &UndoTree, id: TransactionId, undo: bool) {
        let Some(node) = tree.nodes.iter().find(|node| node.transaction == id) else {
            return;
        };
        self.state = if undo { node.parent } else { node.seq };
        self.time = second(node);
        if let Some(&write) = node.saves.last() {
            self.write = if undo { write - 1 } else { write };
        }
    }

    /// Keeps it in `state` for the next step.
    fn keep(&self, state: &mut crate::VimState, origin: &Origin, buffer: &mut Buffer) {
        let kept = Kept {
            time: Some((buffer.history_revision(), self.time)),
            write: Some(KeptWrite {
                newest: self.newest_write,
                write: self.write,
                state: self.state,
                last: self.last,
            }),
        };
        state.undo_kept.set(origin, kept, buffer);
    }
}

/// The tree's nodes in the order nvim weighs them for a step by time or
/// write: from the root down, each state's children the newest first,
/// each with its own below it before the next.
fn tree_order(tree: &UndoTree) -> Vec<&UndoNode> {
    let mut order = Vec::with_capacity(tree.nodes.len());
    let mut stack = vec![0];
    while let Some(at) = stack.pop() {
        if let Some(node) = tree.node(at) {
            order.push(node);
        }
        // The oldest pushed first, so the newest is taken first.
        stack.extend(tree.children(at).map(|node| node.seq));
        if order.len() > tree.nodes.len() {
            break;
        }
    }
    order
}

/// Where a step of `step` (back if negative) by `measure` from `place`
/// goes in `tree`, as nvim picks (`:help undo-branches`): `None` when
/// there's nowhere to go that way. See `ex/earlier.rs` for the rules.
pub(crate) fn plan(tree: &UndoTree, place: &Place, step: i64, measure: Measure) -> Option<Goal> {
    let back = step < 0;
    let at = |seq: u64| Goal {
        state: seq,
        redo: None,
    };
    let step = i128::from(step);
    let mut target = match measure {
        Measure::Changes => i128::from(place.state) + step,
        Measure::Seconds => i128::from(place.time) + step,
        Measure::Writes if back => {
            // Changes since the write count as one going back.
            let saved = tree
                .node(place.state)
                .is_some_and(|node| !node.saves.is_empty());
            i128::from(place.write) + step + i128::from(!saved)
        }
        Measure::Writes => i128::from(place.write) + step,
    };
    if !back {
        let last = i128::from(tree.last);
        match measure {
            // Past the newest write is the newest change.
            Measure::Writes if target > i128::from(place.newest_write) => {
                return (tree.last != place.state && tree.node(tree.last).is_some())
                    .then(|| at(tree.last));
            }
            Measure::Changes => target = target.min(last),
            _ => {}
        }
    }
    if target <= 0 {
        return Some(at(0));
    }
    let value = |node: &UndoNode| -> Option<i128> {
        match measure {
            Measure::Changes => Some(i128::from(node.seq)),
            Measure::Seconds => Some(i128::from(second(node))),
            // A state's newest write.
            Measure::Writes => node.saves.last().map(|&write| i128::from(write)),
        }
    };
    let order = tree_order(tree);
    // A change number or write that's there is where it goes, whichever
    // way it is.
    if measure != Measure::Seconds
        && let Some(node) = order.iter().find(|node| value(node) == Some(target))
    {
        return Some(at(node.seq));
    }
    // Otherwise the nearest that way: back, a change at or before the
    // current state's; forward, one after it. A time two changes share
    // goes to the older of them back, the newer forward; two equally near
    // otherwise, to the first in the tree's order.
    let mut best: Option<(&UndoNode, i128)> = None;
    for &node in &order {
        let ahead = node.seq > place.state;
        let Some(val) = value(node).filter(|_| ahead != back) else {
            continue;
        };
        let better = match best {
            None => true,
            Some((best, best_val)) if measure == Measure::Seconds && val == best_val => {
                if back {
                    node.seq < best.seq
                } else {
                    node.seq > best.seq
                }
            }
            Some((_, best_val)) => (val - target).abs() < (best_val - target).abs(),
        };
        if better {
            best = Some((node, val));
        }
    }
    let (node, _) = best?;
    // Back, it goes to before that change, which redo then makes again.
    Some(match back {
        true => Goal {
            state: node.parent,
            redo: Some(node.seq),
        },
        false => at(node.seq),
    })
}

/// `g-`, `g+`, `:earlier` and `:later`: a step of `step` (back if
/// negative) through the undo tree of `actor`'s origin by `measure`, as
/// [`plan`] picks and [`walk`] goes. Reaching the oldest or newest state
/// stops there without failing, as in nvim.
pub(crate) fn travel(
    target: &mut VimTarget<'_>,
    actor: &Actor,
    step: i64,
    measure: Measure,
) -> Result<Dispatched<TransactionId>, CommandError> {
    crate::commands::follow(target);
    crate::insert::adopt_closing(target.state);
    let origin = origin(actor);
    let tree = target.model.buffer().undo_tree(&origin);
    let place = Place::now(target.state, &origin, &target.model.buffer(), &tree);
    let Some(goal) = plan(&tree, &place, step, measure) else {
        place.keep(target.state, &origin, &mut target.model.buffer_mut());
        return Ok(Dispatched::new(Effect::Nothing));
    };
    walk(target, &origin, &tree, place, goal)
}

/// `:undo {N}`: to the state after change `seq` (0 before the first), as
/// [`walk`] goes; `Ok(None)` if the tree has no such state.
pub(crate) fn undo_to(
    target: &mut VimTarget<'_>,
    actor: &Actor,
    seq: u64,
) -> Result<Option<Dispatched<TransactionId>>, CommandError> {
    crate::commands::follow(target);
    crate::insert::adopt_closing(target.state);
    let origin = origin(actor);
    let tree = target.model.buffer().undo_tree(&origin);
    if !tree.contains(seq) {
        return Ok(None);
    }
    let place = Place::now(target.state, &origin, &target.model.buffer(), &tree);
    let goal = Goal {
        state: seq,
        redo: None,
    };
    walk(target, &origin, &tree, place, goal).map(Some)
}

/// Takes `origin`'s history from `place` in `tree` to `goal`: undoes its
/// changes up to the common ancestor, then redoes those down to the goal
/// state, each as `u` and `<C-r>` would (the marks are theirs, the caret
/// the last step's), and picks the goal's redo branch; after it `u` and
/// `<C-r>` walk the branch it went to. Every step is checked first
/// (`fe_editor::EditorModel::undo_to`), so if one would undo or redo
/// text another origin's edit has since changed, the walk fails and
/// nothing changes.
fn walk(
    target: &mut VimTarget<'_>,
    origin: &Origin,
    tree: &UndoTree,
    mut place: Place,
    goal: Goal,
) -> Result<Dispatched<TransactionId>, CommandError> {
    let VimTarget { model, state, .. } = target;
    let goals = kept_goals(model, state);
    // The whole walk at once: fe-editor checks every step first, then
    // takes back and makes again the very nodes the path names, each with
    // `u` and `<C-r>`'s carets (not whatever plain undo or redo would pick,
    // which can differ for a transaction set aside or a state held with a
    // later one).
    let (walked, _) = model.run_as(origin.clone(), |model| model.undo_to(goal.state));
    let stepped: Vec<(TransactionId, bool)> = match walked {
        Ok(steps) => (steps.unwrap_or_default().into_iter())
            .map(|(id, kind)| (id, kind == EditKind::Undo))
            .collect(),
        Err(error) => {
            place.keep(state, origin, &mut model.buffer_mut());
            return Err(CommandError::new(error.to_string()));
        }
    };
    // The marks each step puts back, as `u` and `<C-r>` would, in turn.
    for &(id, undo) in &stepped {
        let outgoing = undo_marks::outgoing(state, model);
        undo_marks::reverted(state, id, outgoing);
        place.stepped(tree, id, undo);
    }
    if let Some(child) = goal.redo {
        let _ = model.buffer_mut().set_redo_branch(origin, child);
    }
    place.keep(state, origin, &mut model.buffer_mut());
    let Some(&(last, undo)) = stepped.last() else {
        return Ok(Dispatched::new(Effect::Nothing));
    };
    land(model, state, last, !undo);
    // Unlike `u` and `<C-r>`, nvim's walk keeps the column `j` and `k`
    // aim for.
    let heads: Vec<usize> = (model.selections().iter())
        .map(|selection| selection.head())
        .collect();
    let goals = (heads.iter().enumerate())
        .map(|(ix, &head)| (head, goals.get(ix).or(goals.first()).copied().flatten()))
        .collect();
    state.goals = Some((model.snapshot().version(), goals));
    let made = stepped.into_iter().map(|(id, _)| id).collect();
    Ok(Dispatched::new(Effect::Changed).with_transactions(made))
}
