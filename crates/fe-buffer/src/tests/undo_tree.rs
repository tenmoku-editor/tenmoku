//! The undo tree: walks reach each state's text, other origins interleave
//! under the usual conflict rules, and the history limit drops abandoned
//! branches first.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use proptest::prelude::*;
use rand::{Rng, SeedableRng, rngs::StdRng};

use super::{
    ai, disjoint_ranges,
    ideal::{Ideal, UniqueChars, keeps_order, random_batch},
    is_user, random_insert,
};
use crate::*;

/// What a single-origin session's tree should be, kept apart from the
/// buffer's: each state's parent and text, the current state, and the
/// child redo takes from each state.
#[derive(Default)]
struct Model {
    parent: HashMap<u64, u64>,
    texts: HashMap<u64, String>,
    redo: HashMap<u64, u64>,
    current: u64,
    last: u64,
}

impl Model {
    fn new(text: &str) -> Self {
        let mut model = Self::default();
        model.texts.insert(0, text.to_string());
        model
    }

    fn made(&mut self, text: String) {
        self.last += 1;
        self.redo.remove(&self.current);
        self.parent.insert(self.last, self.current);
        self.texts.insert(self.last, text);
        self.current = self.last;
    }

    fn undo(&mut self) -> bool {
        if self.current == 0 {
            return false;
        }
        let parent = self.parent[&self.current];
        self.redo.insert(parent, self.current);
        self.current = parent;
        true
    }

    fn redo(&mut self) -> bool {
        match self.redo.get(&self.current) {
            Some(&child) => {
                self.current = child;
                true
            }
            None => false,
        }
    }

    fn ancestry(&self, mut at: u64) -> Vec<u64> {
        let mut chain = Vec::new();
        while at != 0 {
            chain.push(at);
            at = self.parent[&at];
        }
        chain
    }

    fn undo_to(&mut self, seq: u64) {
        let up = self.ancestry(self.current);
        let down = self.ancestry(seq);
        let fork = down.iter().copied().find(|at| up.contains(at)).unwrap_or(0);
        for &at in up.iter().take_while(|&&at| at != fork) {
            self.redo.insert(self.parent[&at], at);
        }
        for &at in down.iter().take_while(|&&at| at != fork) {
            self.redo.insert(self.parent[&at], at);
        }
        self.current = seq;
    }

    /// The current branch, root side first: the path, then the redo chain.
    fn branch(&self) -> Vec<u64> {
        let mut branch = self.ancestry(self.current);
        branch.reverse();
        let mut at = self.current;
        while let Some(&child) = self.redo.get(&at) {
            branch.push(child);
            at = child;
        }
        branch
    }
}

/// One random step of a single-origin session, mirrored in `model`.
fn random_walk_step(rng: &mut StdRng, buffer: &mut Buffer, model: &mut Model) {
    let user = Origin::User;
    let tree = buffer.undo_tree(&user);
    match rng.random_range(0..100) {
        0..40 => {
            let text = buffer.text().to_string();
            let count = rng.random_range(1..3);
            let edits: Vec<(Range<usize>, String)> = disjoint_ranges(rng, &text, count)
                .into_iter()
                .map(|range| (range, random_insert(rng)))
                .collect();
            if buffer.edit(edits, user).is_some() {
                model.made(buffer.text().to_string());
            }
        }
        40..60 => {
            let undid = buffer.undo(is_user).expect("one origin never conflicts");
            assert_eq!(undid.is_some(), model.undo());
        }
        60..75 => {
            let redid = buffer.redo(is_user).expect("one origin never conflicts");
            assert_eq!(redid.is_some(), model.redo());
        }
        75..90 => {
            let seq = if rng.random_bool(0.05) {
                model.last + 1
            } else {
                let states: Vec<u64> = [0]
                    .into_iter()
                    .chain(model.parent.keys().copied())
                    .collect();
                states[rng.random_range(0..states.len())]
            };
            let walked = buffer
                .undo_to(&user, seq)
                .expect("one origin never conflicts");
            if tree.contains(seq) {
                let steps = walked.expect("a state of the tree");
                let path = buffer.undo_path(&user, seq).unwrap().unwrap();
                assert!(
                    path.undo.is_empty() && path.redo.is_empty(),
                    "already there"
                );
                model.undo_to(seq);
                // Each node undone or redone once.
                let distinct: HashSet<TransactionId> = steps.iter().map(|(id, _)| *id).collect();
                assert_eq!(distinct.len(), steps.len());
            } else {
                assert_eq!(walked, None);
            }
        }
        _ => {
            let children: Vec<u64> = tree.children(tree.current).map(|node| node.seq).collect();
            let pick = if !children.is_empty() && rng.random_bool(0.8) {
                children[rng.random_range(0..children.len())]
            } else {
                rng.random_range(0..=model.last + 1)
            };
            let chose = buffer.set_redo_branch(&user, pick);
            if children.contains(&pick) {
                assert_eq!(chose, Ok(()));
                model.redo.insert(model.current, pick);
            } else {
                assert_eq!(chose, Err(BranchError::NotAChild(pick)));
            }
        }
    }
}

/// A random single-origin session of `steps` steps. With `check`, every
/// step checks the buffer against the model.
fn walk_session(seed: u64, steps: usize, check: bool) -> (Buffer, Model) {
    let mut rng = StdRng::seed_from_u64(seed);
    let initial = "fn main() {\n    let x = 1;\n}\n";
    let mut buffer = Buffer::new(initial);
    let mut model = Model::new(initial);
    let events = buffer.subscribe();
    for _ in 0..steps {
        random_walk_step(&mut rng, &mut buffer, &mut model);
        if check {
            events.drain();
            check_states(&buffer, &model, &events);
        }
    }
    (buffer, model)
}

fn check_states(buffer: &Buffer, model: &Model, events: &Subscription) {
    let user = Origin::User;
    let tree = buffer.undo_tree(&user);
    assert_eq!(tree.current, model.current, "current state");
    assert_eq!(tree.last, model.last, "change numbers");
    assert_eq!(buffer.text().to_string(), model.texts[&model.current]);
    assert_eq!(tree.redo, model.redo.get(&model.current).copied(), "redo");
    let mut seqs: Vec<u64> = model.parent.keys().copied().collect();
    seqs.sort_unstable();
    assert_eq!(
        tree.nodes.iter().map(|node| node.seq).collect::<Vec<_>>(),
        seqs,
        "no node goes without a limit"
    );
    let (version, revision) = (buffer.version(), buffer.history_revision());
    for seq in [0].into_iter().chain(seqs) {
        if seq != 0 {
            assert_eq!(tree.node(seq).unwrap().parent, model.parent[&seq]);
        }
        let text = buffer
            .text_at(&user, seq)
            .expect("one origin never conflicts");
        assert_eq!(
            text.map(|text| text.to_string()).as_ref(),
            Some(&model.texts[&seq]),
            "text_at({seq})"
        );
    }
    assert_eq!(buffer.version(), version);
    assert_eq!(buffer.history_revision(), revision);
    assert!(events.drain().is_empty(), "text_at emits nothing");
    assert!(matches!(buffer.text_at(&user, model.last + 1), Ok(None)));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, max_shrink_iters: 0, ..ProptestConfig::default() })]

    /// With one origin, every undo, redo and walk lands on a state whose
    /// text is the one recorded when it was made, and `text_at` gives each
    /// state's without changing the buffer.
    #[test]
    fn any_walk_reaches_the_states_text(seed in any::<u64>()) {
        walk_session(seed, 40, true);
    }
}

/// The user's transactions active in `ideal` among `tree`'s nodes.
fn active(tree: &UndoTree, ideal: &Ideal) -> HashSet<TransactionId> {
    (tree.nodes.iter())
        .map(|node| node.transaction)
        .filter(|id| !ideal.undone.contains(id))
        .collect()
}

fn path_transactions(tree: &UndoTree, seq: u64) -> HashSet<TransactionId> {
    (tree.path(seq).into_iter())
        .map(|at| tree.node(at).unwrap().transaction)
        .collect()
}

/// A session of user and AI edits, undos and redos, and the user's walks,
/// against ideal.rs's reference.
fn mixed_walks(seed: u64) -> Result<(), TestCaseError> {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut chars = UniqueChars(0);
    let initial_len = rng.random_range(0..12);
    let initial = chars.string(&mut rng, initial_len);
    let mut buffer = Buffer::new(&initial);
    let mut ideal = Ideal::new(&initial);
    let mut seen = vec![initial.clone()];
    let user = Origin::User;
    let events = buffer.subscribe();
    let mut hot: Vec<usize> = Vec::new();
    let mut walks = 0;
    // Each origin's set_redo_branch choice, until its own undo, redo or
    // change: another origin's steps leave it.
    let mut chosen: HashMap<Origin, TransactionId> = HashMap::new();
    for step in 0..60 {
        let before = buffer.text().to_string();
        let roll = rng.random_range(0..100);
        let origin = if rng.random_bool(0.6) {
            user.clone()
        } else {
            ai()
        };
        let filter = |o: &Origin| *o == origin;
        match roll {
            0..45 => {
                let edits = random_batch(&mut rng, &before, &hot, &mut chars);
                if let Some(id) = buffer.edit(edits.clone(), origin.clone()) {
                    ideal.edit(id, &before, &edits);
                    chosen.remove(&origin);
                }
            }
            45..60 => match buffer.undo(filter) {
                Ok(Some(id)) => {
                    ideal.undone.insert(id);
                    chosen.remove(&origin);
                }
                Ok(None) => {}
                Err(UndoError::Conflict(_)) => {
                    prop_assert_eq!(buffer.text().to_string(), before.clone())
                }
            },
            60..72 => match buffer.redo(filter) {
                Ok(Some(id)) => {
                    ideal.undone.remove(&id);
                    if let Some(chose) = chosen.remove(&origin) {
                        prop_assert_eq!(id, chose, "step {}: redo takes the branch chosen", step);
                    }
                }
                Ok(None) => prop_assert!(!chosen.contains_key(&origin), "step {}", step),
                Err(UndoError::Conflict(_)) => {
                    prop_assert_eq!(buffer.text().to_string(), before.clone())
                }
            },
            72..80 => {
                let tree = buffer.undo_tree(&origin);
                let children: Vec<&UndoNode> = tree.children(tree.current).collect();
                if !children.is_empty() {
                    let child = children[rng.random_range(0..children.len())];
                    prop_assert_eq!(buffer.set_redo_branch(&origin, child.seq), Ok(()));
                    chosen.insert(origin.clone(), child.transaction);
                }
            }
            _ => {
                let tree = buffer.undo_tree(&user);
                let states: Vec<u64> = [0]
                    .into_iter()
                    .chain(tree.nodes.iter().map(|node| node.seq))
                    .collect();
                let seq = states[rng.random_range(0..states.len())];
                let (version, revision) = (buffer.version(), buffer.history_revision());
                match buffer.undo_to(&user, seq) {
                    Err(UndoError::Conflict(_)) => {
                        prop_assert_eq!(buffer.text().to_string(), before.clone(), "step {}", step);
                        prop_assert_eq!(buffer.version(), version);
                        prop_assert_eq!(buffer.history_revision(), revision);
                        prop_assert_eq!(buffer.undo_tree(&user), tree);
                    }
                    Ok(walked) => {
                        let steps = walked.expect("a state of the tree");
                        walks += 1;
                        if !steps.is_empty() {
                            chosen.remove(&user);
                        }
                        for (id, kind) in steps {
                            match kind {
                                EditKind::Undo => ideal.undone.insert(id),
                                EditKind::Redo => ideal.undone.remove(&id),
                                EditKind::Edit => unreachable!("a walk only undoes and redoes"),
                            };
                        }
                        let after = buffer.undo_tree(&user);
                        prop_assert_eq!(after.current, seq);
                        prop_assert_eq!(active(&after, &ideal), path_transactions(&after, seq));
                    }
                }
            }
        }
        // The user's applied transactions are the path to the current state.
        let tree = buffer.undo_tree(&user);
        prop_assert_eq!(
            active(&tree, &ideal),
            path_transactions(&tree, tree.current),
            "step {}",
            step
        );
        // ideal.rs's checks: the reference's characters, in no new order.
        let (actual, expected) = (buffer.text().to_string(), ideal.text());
        let mut actual_chars: Vec<char> = actual.chars().collect();
        let mut expected_chars: Vec<char> = expected.chars().collect();
        actual_chars.sort_unstable();
        expected_chars.sort_unstable();
        prop_assert_eq!(
            actual_chars,
            expected_chars,
            "step {}: {:?} vs {:?}",
            step,
            actual,
            expected
        );
        prop_assert!(
            seen.iter().all(|earlier| keeps_order(earlier, &actual)),
            "step {}: reordered: {:?}",
            step,
            actual
        );
        seen.push(actual);
        for event in events.drain() {
            if let BufferEvent::Edited { edits, .. } = event {
                hot = edits
                    .iter()
                    .flat_map(|edit| [edit.new.start, edit.new.end])
                    .collect();
            }
        }
    }
    let _ = walks;
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, max_shrink_iters: 0, ..ProptestConfig::default() })]

    /// With an AI's edits interleaved, a walk of the user's tree is a run of
    /// the user's undos and redos: all of it, leaving the user's path to
    /// the state active and the text as the reference has it, or a conflict
    /// that changes nothing.
    #[test]
    fn walks_match_the_reference_with_other_origins(seed in any::<u64>()) {
        mixed_walks(seed)?;
    }
}

/// The nodes off `branch`, as a tree's leaves would go least recently made
/// first: the order the history limit drops them in.
fn leaf_order(tree: &UndoTree, branch: &[u64]) -> Vec<u64> {
    let mut left: Vec<&UndoNode> = (tree.nodes.iter())
        .filter(|node| !branch.contains(&node.seq))
        .collect();
    let mut order = Vec::new();
    while !left.is_empty() {
        let leaf = (left.iter())
            .filter(|node| !left.iter().any(|other| other.parent == node.seq))
            .map(|node| node.seq)
            .min()
            .expect("a tree has leaves");
        order.push(leaf);
        left.retain(|node| node.seq != leaf);
    }
    order
}

#[test]
fn limit_drops_abandoned_branches_first() {
    let user = Origin::User;
    let mut abandoned_then_branch = 0;
    for seed in 0..200u64 {
        let (mut buffer, model) = walk_session(seed, 30, false);
        let before = buffer.undo_tree(&user);
        let branch = model.branch();
        let order = leaf_order(&before, &branch);
        let held = buffer.history_bytes(&user);
        let mut rng = StdRng::seed_from_u64(seed);
        buffer.set_history_limit(rng.random_range(0..=held));
        let after = buffer.undo_tree(&user);
        let kept: HashSet<u64> = after.nodes.iter().map(|node| node.seq).collect();

        // Abandoned leaves go least recently made first...
        let gone: Vec<u64> = order
            .iter()
            .copied()
            .filter(|seq| !kept.contains(seq))
            .collect();
        assert_eq!(gone, order[..gone.len()], "seed {seed}: abandoned order");
        // ...and all of them before any of the current branch, which goes
        // from the root side, keeping its newest.
        let branch_gone = branch.iter().take_while(|seq| !kept.contains(seq)).count();
        assert!(
            branch[branch_gone..].iter().all(|seq| kept.contains(seq)),
            "seed {seed}: the current branch goes from the root side"
        );
        if branch_gone > 0 {
            assert_eq!(gone.len(), order.len(), "seed {seed}: abandoned first");
            assert!(branch_gone < branch.len(), "seed {seed}: the newest stays");
            abandoned_then_branch += usize::from(!order.is_empty());
        }
        // No node without its parent chain.
        for node in &after.nodes {
            assert!(
                after.contains(node.parent),
                "seed {seed}: {} orphaned",
                node.seq
            );
        }
        assert_eq!(
            after.dropped,
            (before.nodes.len() - after.nodes.len()) as u64
        );
        assert_eq!(buffer.history_bytes(&user), buffer.kept_entry_bytes(&user));
        if !kept.is_empty() {
            assert!(buffer.history_bytes(&user) <= buffer.history_limit() || kept.len() == 1);
        }

        // Undo and redo still walk what's left of the current branch, from
        // where they were.
        let current_kept = model.current == 0 || kept.contains(&model.current);
        if current_kept && branch_gone == 0 {
            assert_eq!(after.current, model.current);
            assert_eq!(buffer.text().to_string(), model.texts[&model.current]);
            for seq in &kept {
                let text = buffer.text_at(&user, *seq).unwrap().unwrap();
                assert_eq!(
                    text.to_string(),
                    model.texts[seq],
                    "seed {seed}: text_at({seq})"
                );
            }
        }
    }
    assert!(abandoned_then_branch > 0, "some sessions dropped both");

    // A dropped current-branch entry takes the branches forking at or
    // before it, even ones the limit could have kept.
    let mut buffer = Buffer::new("");
    at(&mut buffer, "a"); // 1
    buffer.undo(is_user).unwrap();
    at(&mut buffer, "b"); // 2, 1 abandoned at the root
    at(&mut buffer, "c"); // 3
    buffer.undo(is_user).unwrap();
    at(&mut buffer, "d"); // 4, 3 abandoned at 2
    assert_eq!(buffer.undo_tree(&user).nodes.len(), 4);
    buffer.set_history_limit(buffer.kept_entry_bytes(&user) - 1);
    let tree = buffer.undo_tree(&user);
    // The least recently made leaf went alone.
    assert_eq!(
        tree.nodes.iter().map(|n| n.seq).collect::<Vec<_>>(),
        [2, 3, 4]
    );
    // Compacting below the current branch's first entry takes it and the
    // branch forking at it, though the branch's own batches are above the
    // floor; the next current-branch node hangs from the root.
    let floor = buffer.version();
    buffer.compact_log(Version(floor.0 - 3));
    let tree = buffer.undo_tree(&user);
    assert_eq!(
        tree.nodes
            .iter()
            .map(|n| (n.seq, n.parent))
            .collect::<Vec<_>>(),
        [(4, 0)]
    );
    assert_eq!(tree.dropped, 3);
    assert_eq!(buffer.history_bytes(&user), buffer.kept_entry_bytes(&user));
    assert_eq!(buffer.text().to_string(), "bd");
    assert!(buffer.undo(is_user).unwrap().is_some());
    assert_eq!(buffer.text().to_string(), "b");
    assert_eq!(buffer.undo(is_user), Ok(None));

    // compact_log drops an abandoned branch's entries by the undone-entry
    // rule (a batch below the floor), with their descendants, counted.
    let mut buffer = Buffer::new("");
    at(&mut buffer, "a"); // 1
    at(&mut buffer, "b"); // 2
    buffer.undo(is_user).unwrap();
    buffer.undo(is_user).unwrap();
    let floor = buffer.version();
    at(&mut buffer, "c"); // 3, 1 and 2 abandoned at the root
    buffer.did_save();
    buffer.compact_log(floor);
    let tree = buffer.undo_tree(&user);
    assert_eq!(tree.nodes.iter().map(|n| n.seq).collect::<Vec<_>>(), [3]);
    assert_eq!(tree.dropped, 2);
    assert_eq!(buffer.history_bytes(&user), buffer.kept_entry_bytes(&user));
    // A save on the current branch still counts: the abandoned entries
    // dropped would have been discarded before branches were kept.
    assert_eq!(buffer.history_writes(is_user).len(), 1);
}

/// Appends `text` as one user transaction.
fn at(buffer: &mut Buffer, text: &str) -> TransactionId {
    let end = buffer.len();
    buffer.edit([(end..end, text)], Origin::User).unwrap()
}

fn text_of(buffer: &Buffer, seq: u64) -> String {
    let text = buffer.text_at(&Origin::User, seq).unwrap();
    text.unwrap_or_else(|| panic!("no state {seq}")).to_string()
}

/// In "...", an empty transaction `t` set aside while the user appends `n`
/// (and, with `ai_too`, the AI appends "a" after it), then `t`'s first
/// batch: "t" at 0.
fn set_aside(ai_too: bool) -> (Buffer, TransactionId, TransactionId) {
    let mut buffer = Buffer::new("...");
    let t = buffer.start_transaction(Origin::User);
    let n = buffer.with_transaction_aside(|buffer| {
        let n = at(buffer, "n");
        if ai_too {
            buffer.edit([(4..4, "a")], ai()).unwrap();
        }
        n
    });
    buffer.edit([(0..0, "t")], Origin::User).unwrap();
    assert_eq!(buffer.end_transaction(), Some(t));
    (buffer, t, n)
}

#[test]
fn a_set_aside_transaction_keeps_undo_order() {
    for ai_too in [false, true] {
        let a = if ai_too { "a" } else { "" };
        let (mut buffer, t, n) = set_aside(ai_too);
        // t is made from n's state, the newest change, but stays where it
        // was started in the history, as on main.
        let tree = buffer.undo_tree(&Origin::User);
        let shape: Vec<(u64, u64)> = tree.nodes.iter().map(|n| (n.seq, n.parent)).collect();
        assert_eq!(shape, [(1, 0), (2, 1)]);
        assert_eq!(
            (
                tree.node(1).unwrap().transaction,
                tree.node(2).unwrap().transaction
            ),
            (n, t)
        );
        assert_eq!(tree.current, 2);
        // Every state keeps the text it was made with.
        assert_eq!(text_of(&buffer, 0), format!("...{a}"));
        assert_eq!(text_of(&buffer, 1), format!("...n{a}"));
        assert_eq!(text_of(&buffer, 2), format!("t...n{a}"));
        if ai_too {
            // Undo of every origin takes back the newest in the history
            // first, the AI's, as on main.
            let mut copy = set_aside(true).0;
            assert!(
                matches!(copy.undo(|_| true), Ok(Some(id)) if !copy.undo_tree(&Origin::User).nodes.iter().any(|node| node.transaction == id))
            );
            assert_eq!(copy.text().to_string(), "t...n");
        }

        // Undo takes back n first, as on main, then t; redo brings back the
        // most recently undone first.
        assert_eq!(buffer.undo(is_user), Ok(Some(n)));
        assert_eq!(buffer.text().to_string(), format!("t...{a}"));
        // In between, no state's text: every state still reads as made.
        for (seq, text) in [
            (0, format!("...{a}")),
            (1, format!("...n{a}")),
            (2, format!("t...n{a}")),
        ] {
            assert_eq!(text_of(&buffer, seq), text);
        }
        assert_eq!(buffer.undo(is_user), Ok(Some(t)));
        assert_eq!(buffer.text().to_string(), format!("...{a}"));
        assert_eq!(buffer.undo_tree(&Origin::User).current, 0);
        assert_eq!(buffer.redo(is_user), Ok(Some(t)));
        assert_eq!(buffer.redo(is_user), Ok(Some(n)));
        assert_eq!(buffer.redo(is_user), Ok(None));
        assert_eq!(buffer.text().to_string(), format!("t...n{a}"));
        assert_eq!(buffer.undo_tree(&Origin::User).current, 2);

        // Walks go by the tree: back to n's state by undoing t alone, the
        // reverse of the order they were made in.
        let path = buffer.undo_path(&Origin::User, 1).unwrap().unwrap();
        assert_eq!((path.undo, path.redo), (vec![2], vec![]));
        let steps = buffer.undo_to(&Origin::User, 1).unwrap().unwrap();
        assert_eq!(steps, [(t, EditKind::Undo)]);
        assert_eq!(buffer.text().to_string(), format!("...n{a}"));
        assert_eq!(buffer.undo_tree(&Origin::User).current, 1);
        assert_eq!(buffer.undo_tree(&Origin::User).redo, Some(2));
        assert_eq!(
            buffer.undo_to(&Origin::User, 2).unwrap().unwrap(),
            [(t, EditKind::Redo)]
        );
        assert_eq!(buffer.text().to_string(), format!("t...n{a}"));
    }
}

#[test]
fn a_change_made_between_keeps_its_text() {
    // After undo takes n back from under t, a new change x is made from
    // the root with t still applied: its state holds t too.
    let (mut buffer, t, n) = set_aside(false);
    assert_eq!(buffer.undo(is_user), Ok(Some(n)));
    let x = buffer.edit([(2..2, "x")], Origin::User).unwrap();
    assert_eq!(buffer.text().to_string(), "t.x..");
    let tree = buffer.undo_tree(&Origin::User);
    let node = tree.node(3).unwrap();
    assert_eq!(
        (node.parent, node.with.clone(), tree.current),
        (0, vec![2], 3)
    );
    assert_eq!((tree.path(3), tree.state(3)), (vec![3], vec![2, 3]));
    for (seq, text) in [(0, "..."), (1, "...n"), (2, "t...n"), (3, "t.x..")] {
        assert_eq!(text_of(&buffer, seq), text);
    }
    // As on main, where the new change discarded n: undo takes x then t,
    // redo brings them back the other way.
    assert_eq!(buffer.redo(is_user), Ok(None));
    assert_eq!(buffer.undo(is_user), Ok(Some(x)));
    assert_eq!(buffer.undo(is_user), Ok(Some(t)));
    assert_eq!(buffer.redo(is_user), Ok(Some(t)));
    assert_eq!(buffer.redo(is_user), Ok(Some(x)));
    assert_eq!(buffer.text().to_string(), "t.x..");
    for (seq, text) in [
        (1, "...n"),
        (2, "t...n"),
        (0, "..."),
        (3, "t.x.."),
        (2, "t...n"),
        (3, "t.x.."),
    ] {
        buffer.undo_to(&Origin::User, seq).unwrap().unwrap();
        assert_eq!(buffer.text().to_string(), text, "at {seq}");
        assert_eq!(buffer.undo_tree(&Origin::User).current, seq);
    }
    // The limit keeps every kept node's parent and with-states.
    buffer.set_history_limit(0);
    let tree = buffer.undo_tree(&Origin::User);
    for node in &tree.nodes {
        assert!(tree.contains(node.parent), "{tree:?}");
        assert!(node.with.iter().all(|&seq| tree.contains(seq)), "{tree:?}");
    }
    assert_eq!(
        buffer.history_bytes(&Origin::User),
        buffer.kept_entry_bytes(&Origin::User)
    );
}

#[test]
fn a_set_aside_transaction_keeps_save_marks() {
    let numbers = |buffer: &Buffer| -> Vec<(u64, Option<TransactionId>)> {
        (buffer.history_writes(is_user).iter())
            .map(|write| (write.number, write.transaction))
            .collect()
    };
    // Saved at n at once, and from a snapshot written after t's batch.
    let mut buffer = Buffer::new("...");
    let t = buffer.start_transaction(Origin::User);
    let (n, snapshot) = buffer.with_transaction_aside(|buffer| {
        let n = at(buffer, "n");
        buffer.did_save(); // 1
        (n, buffer.save_snapshot())
    });
    buffer.edit([(0..0, "t")], Origin::User).unwrap();
    buffer.did_save_snapshot(&snapshot, None); // 2
    assert_eq!(numbers(&buffer), [(1, Some(n)), (2, Some(n))]);
    assert_eq!(
        buffer.undo_tree(&Origin::User).node(1).unwrap().saves,
        [1, 2]
    );
    // t growing doesn't touch n's state.
    buffer.edit([(0..0, "T")], Origin::User).unwrap();
    buffer.end_transaction();
    assert_eq!(numbers(&buffer), [(1, Some(n)), (2, Some(n))]);

    // A save at t's state notices a later batch on its ancestor n, and
    // so do those at n.
    buffer.did_save(); // 3
    assert_eq!(numbers(&buffer), [(1, Some(n)), (2, Some(n)), (3, Some(t))]);
    assert_eq!(buffer.undo_tree(&Origin::User).node(2).unwrap().saves, [3]);
    let end = buffer.len();
    buffer.edit_in(n, [(end..end, "!")]).unwrap().unwrap();
    assert_eq!(numbers(&buffer), []);
    let tree = buffer.undo_tree(&Origin::User);
    assert!(
        tree.nodes.iter().all(|node| node.saves.is_empty()),
        "{tree:?}"
    );
}

/// A random user edit, recording the text of each node it makes.
fn recorded_edit(rng: &mut StdRng, buffer: &mut Buffer, texts: &mut HashMap<u64, String>) {
    let text = buffer.text().to_string();
    let count = rng.random_range(1..3);
    let edits: Vec<(Range<usize>, String)> = disjoint_ranges(rng, &text, count)
        .into_iter()
        .map(|range| (range, random_insert(rng)))
        .collect();
    let last = buffer.undo_tree(&Origin::User).last;
    buffer.edit(edits, Origin::User);
    let tree = buffer.undo_tree(&Origin::User);
    if tree.last > last {
        texts.insert(tree.last, buffer.text().to_string());
    }
}

/// Random single-origin sessions where set-aside transactions get their
/// first batch late: every kept state keeps the text it was made with,
/// walks that go through land on it, and the limit leaves no orphan.
fn late_session(seed: u64) -> Result<(usize, usize), TestCaseError> {
    let mut rng = StdRng::seed_from_u64(seed);
    let user = Origin::User;
    let mut buffer = Buffer::new("fn main() {\n    let x = 1;\n}\n");
    let mut texts: HashMap<u64, String> = HashMap::from([(0, buffer.text().to_string())]);
    let (mut walked, mut conflicts) = (0, 0);
    for _ in 0..40 {
        match rng.random_range(0..100) {
            0..30 => recorded_edit(&mut rng, &mut buffer, &mut texts),
            30..45 => {
                // A late transaction: started, set aside over newer edits,
                // then its first batch.
                buffer.start_transaction(user.clone());
                buffer.with_transaction_aside(|buffer| {
                    for _ in 0..rng.random_range(1..3) {
                        recorded_edit(&mut rng, buffer, &mut texts);
                    }
                });
                recorded_edit(&mut rng, &mut buffer, &mut texts);
                buffer.end_transaction();
            }
            45..60 => {
                let _ = buffer.undo(is_user);
            }
            60..72 => {
                let _ = buffer.redo(is_user);
            }
            _ => {
                let tree = buffer.undo_tree(&user);
                let states: Vec<u64> = [0]
                    .into_iter()
                    .chain(tree.nodes.iter().map(|n| n.seq))
                    .collect();
                let seq = states[rng.random_range(0..states.len())];
                let before = (
                    buffer.text().to_string(),
                    buffer.history_revision(),
                    tree.clone(),
                );
                match buffer.undo_to(&user, seq) {
                    Ok(Some(_)) => {
                        walked += 1;
                        prop_assert_eq!(
                            &buffer.text().to_string(),
                            &texts[&seq],
                            "walked to {}",
                            seq
                        );
                        prop_assert_eq!(buffer.undo_tree(&user).current, seq);
                    }
                    Ok(None) => prop_assert!(false, "{} is a state", seq),
                    Err(UndoError::Conflict(_)) => {
                        conflicts += 1;
                        let after = (
                            buffer.text().to_string(),
                            buffer.history_revision(),
                            buffer.undo_tree(&user),
                        );
                        prop_assert_eq!(after, before, "a conflict changes nothing");
                    }
                }
            }
        }
        let tree = buffer.undo_tree(&user);
        for node in &tree.nodes {
            prop_assert!(tree.contains(node.parent), "orphan {}", node.seq);
            match buffer.text_at(&user, node.seq) {
                Ok(text) => prop_assert_eq!(
                    &text.unwrap().to_string(),
                    &texts[&node.seq],
                    "state {}",
                    node.seq
                ),
                Err(UndoError::Conflict(_)) => conflicts += 1,
            }
        }
    }
    buffer.set_history_limit(buffer.history_bytes(&user) / 3);
    let tree = buffer.undo_tree(&user);
    for node in &tree.nodes {
        prop_assert!(
            tree.contains(node.parent),
            "orphan {} after trimming",
            node.seq
        );
        prop_assert!(node.with.iter().all(|&seq| tree.contains(seq)));
    }
    prop_assert_eq!(buffer.history_bytes(&user), buffer.kept_entry_bytes(&user));
    Ok((walked, conflicts))
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn late_transactions_keep_each_states_text(seed in any::<u64>()) {
        late_session(seed)?;
    }
}

#[test]
fn late_sessions_mostly_walk() {
    let (mut walked, mut conflicts) = (0, 0);
    for seed in 0..64 {
        let (w, c) = late_session(seed).unwrap();
        walked += w;
        conflicts += c;
    }
    eprintln!("walked {walked}, conflicts {conflicts}");
    assert!(walked > 64 * 3, "walked {walked}, conflicts {conflicts}");
}

#[test]
fn a_save_between_states_is_on_no_node() {
    let numbers = |buffer: &Buffer| -> Vec<(u64, Option<TransactionId>)> {
        (buffer.history_writes(is_user).iter())
            .map(|write| (write.number, write.transaction))
            .collect()
    };
    let no_marks = |buffer: &Buffer| {
        let tree = buffer.undo_tree(&Origin::User);
        tree.root_saves.is_empty() && tree.nodes.iter().all(|node| node.saves.is_empty())
    };
    let (mut buffer, t, n) = set_aside(false);
    // Undo takes n back from under t: the text is no state's.
    assert_eq!(buffer.undo(is_user), Ok(Some(n)));
    buffer.did_save(); // 1
    let snapshot = buffer.save_snapshot();
    // As on main, the save names t, the newest applied, and undo and redo
    // reach it; it's marked on no state of the tree, the root included.
    assert_eq!(numbers(&buffer), [(1, Some(t))]);
    assert!(no_marks(&buffer));
    assert_eq!(buffer.redo(is_user), Ok(Some(n)));
    buffer.did_save_snapshot(&snapshot, None); // 2, written from between
    assert_eq!(numbers(&buffer), [(1, Some(t)), (2, Some(t))]);
    assert!(no_marks(&buffer));
    assert_eq!(buffer.undo(is_user), Ok(Some(n)));
    assert_eq!(buffer.text().to_string(), "t...");
    assert_eq!(numbers(&buffer), [(1, Some(t)), (2, Some(t))]);
    // A batch on t moves both off the text saved.
    buffer.edit_in(t, [(1..1, "!")]).unwrap().unwrap();
    assert_eq!(numbers(&buffer), []);
}

#[test]
fn change_numbers_survive_an_import() {
    let mut buffer = Buffer::new("");
    for text in ["a", "b", "c"] {
        at(&mut buffer, text);
    }
    let record = buffer.export_undo().unwrap();
    buffer.compact_log(buffer.version());
    assert!(buffer.undo_tree(&Origin::User).nodes.is_empty());
    buffer.import_undo(record).unwrap();
    let tree = buffer.undo_tree(&Origin::User);
    // Numbers given out before (1 to 3) aren't given again; the import
    // may skip some.
    let seqs: Vec<u64> = tree.nodes.iter().map(|node| node.seq).collect();
    assert_eq!(seqs.len(), 3);
    assert!(
        seqs[0] > 3 && seqs.windows(2).all(|pair| pair[0] < pair[1]),
        "{seqs:?}"
    );
    assert_eq!((tree.last, tree.current), (seqs[2], seqs[2]));
    at(&mut buffer, "d");
    assert_eq!(buffer.undo_tree(&Origin::User).current, seqs[2] + 1);
}

#[test]
fn a_save_between_states_goes_with_any_transaction_it_held() {
    // t set aside while m and n are made, then t's first batch; undo takes
    // n back from under t, and the save is of m and t, no state's text.
    let mut buffer = Buffer::new("...");
    let t = buffer.start_transaction(Origin::User);
    let (m, n) = buffer.with_transaction_aside(|buffer| (at(buffer, "m"), at(buffer, "n")));
    buffer.edit([(0..0, "t")], Origin::User).unwrap();
    assert_eq!(buffer.end_transaction(), Some(t));
    assert_eq!(buffer.undo(is_user), Ok(Some(n)));
    assert_eq!(buffer.text().to_string(), "t...m");
    buffer.did_save(); // 1
    let saves = |buffer: &Buffer| -> Vec<u64> {
        (buffer.history_writes(is_user).iter())
            .map(|write| write.number)
            .collect()
    };
    assert_eq!(saves(&buffer), [1]);
    // Back at m's state, t is undone but redo still reaches it.
    let seq_of = |buffer: &Buffer, id| {
        let tree = buffer.undo_tree(&Origin::User);
        tree.nodes
            .iter()
            .find(|node| node.transaction == id)
            .unwrap()
            .seq
    };
    let m_seq = seq_of(&buffer, m);
    buffer.undo_to(&Origin::User, m_seq).unwrap().unwrap();
    assert_eq!(buffer.text().to_string(), "...m");
    assert_eq!(saves(&buffer), [1]);
    // A new change abandons t though m stays: the text saved is gone.
    at(&mut buffer, "!");
    assert_eq!(saves(&buffer), Vec::<u64>::new());
}

#[test]
fn an_import_marks_the_saves_at_its_text_on_its_state() {
    // The record: "a" applied, "b" undone.
    let mut from = Buffer::new("");
    at(&mut from, "a");
    at(&mut from, "b");
    from.undo(is_user).unwrap();
    let record = from.export_undo().unwrap();

    let mut buffer = Buffer::new("");
    buffer.did_save(); // 1, at "", which no longer is the text
    buffer.edit([(0..0, "a")], Origin::User).unwrap();
    buffer.compact_log(buffer.version());
    buffer.did_save(); // 2, at "a"
    buffer.import_undo(record).unwrap();
    let tree = buffer.undo_tree(&Origin::User);
    let shape: Vec<(u64, u64)> = tree.nodes.iter().map(|n| (n.seq, n.parent)).collect();
    assert_eq!(shape.len(), 2);
    let (a, b) = (shape[0].0, shape[1].0);
    assert_eq!(shape[1].1, a);
    assert_eq!(tree.current, a);
    assert_eq!(text_of(&buffer, a), "a");
    assert_eq!(text_of(&buffer, b), "ab");
    assert_eq!(text_of(&buffer, 0), "");
    // Save 2 is on a's state, where the text was saved; save 1's text isn't
    // known to be any state's.
    assert_eq!(tree.node(a).unwrap().saves, [2]);
    assert!(tree.node(b).unwrap().saves.is_empty());
    assert!(tree.root_saves.is_empty());

    // Saved before any history: the save is at the record's current state.
    let mut fresh = Buffer::new("a");
    fresh.did_save(); // 1
    fresh.import_undo(from.export_undo().unwrap()).unwrap();
    let tree = fresh.undo_tree(&Origin::User);
    assert_eq!(tree.node(tree.current).unwrap().saves, [1]);
    assert!(tree.root_saves.is_empty());

    // With nothing applied, the current state is the root.
    let mut none = Buffer::new("");
    at(&mut none, "x");
    none.undo(is_user).unwrap();
    let mut fresh = Buffer::new("");
    fresh.did_save(); // 1
    fresh.import_undo(none.export_undo().unwrap()).unwrap();
    let tree = fresh.undo_tree(&Origin::User);
    assert_eq!(tree.current, 0);
    assert_eq!(tree.root_saves, [1]);
    assert!(tree.nodes.iter().all(|node| node.saves.is_empty()));
}

#[test]
fn a_redo_branch_choice_outlasts_other_origins() {
    // t is made from n's state but stays first in the history (C8); undo
    // takes back n, then t, so t is the most recently undone.
    let (mut buffer, t, n) = set_aside(false);
    assert_eq!(buffer.undo(is_user), Ok(Some(n)));
    assert_eq!(buffer.undo(is_user), Ok(Some(t)));
    assert_eq!(buffer.text().to_string(), "...");
    let tree = buffer.undo_tree(&Origin::User);
    assert_eq!((tree.current, tree.redo), (0, Some(2)));
    // Choosing n at the root holds while the AI edits, and while the AI
    // chooses a branch of its own.
    assert_eq!(buffer.set_redo_branch(&Origin::User, 1), Ok(()));
    assert_eq!(buffer.undo_tree(&Origin::User).redo, Some(1));
    let a = buffer.edit([(1..1, "a")], ai()).unwrap();
    assert_eq!(buffer.undo(|origin| *origin == ai()), Ok(Some(a)));
    let ai_child = buffer.undo_tree(&ai()).children(0).next().unwrap().seq;
    assert_eq!(buffer.set_redo_branch(&ai(), ai_child), Ok(()));
    buffer.edit([(2..2, "b")], ai()).unwrap();
    assert_eq!(buffer.undo_tree(&Origin::User).redo, Some(1));
    assert_eq!(buffer.redo(is_user), Ok(Some(n)));
    assert_eq!(buffer.text().to_string(), "..b.n");
    // Spent by that redo: the next takes t, as ever.
    assert_eq!(buffer.redo(is_user), Ok(Some(t)));
    assert_eq!(buffer.text().to_string(), "t..b.n");

    // The origin's own undo spends it too.
    let (mut buffer, t, n) = set_aside(false);
    buffer.undo(is_user).unwrap();
    buffer.undo(is_user).unwrap();
    assert_eq!(buffer.set_redo_branch(&Origin::User, 1), Ok(()));
    assert_eq!(buffer.redo(is_user), Ok(Some(n)));
    assert_eq!(buffer.undo(is_user), Ok(Some(n)));
    // Back at the root, redo takes the most recently undone again: n.
    assert_eq!(buffer.undo_tree(&Origin::User).redo, Some(1));
    assert_eq!(buffer.redo(is_user), Ok(Some(n)));
    assert_eq!(buffer.redo(is_user), Ok(Some(t)));
}
