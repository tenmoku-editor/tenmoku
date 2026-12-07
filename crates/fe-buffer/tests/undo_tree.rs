//! Each origin's undo history as a tree: branches kept, numbered, timed and
//! walked.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use fe_buffer::{BranchError, Buffer, EditKind, Origin, TransactionId, UndoError, UndoTree};

fn user(origin: &Origin) -> bool {
    *origin == Origin::User
}

fn append(buffer: &mut Buffer, text: &str) -> TransactionId {
    let end = buffer.len();
    buffer.edit([(end..end, text)], Origin::User).unwrap()
}

fn shape(tree: &UndoTree) -> Vec<(u64, u64)> {
    tree.nodes
        .iter()
        .map(|node| (node.seq, node.parent))
        .collect()
}

#[test]
fn a_new_change_after_undo_keeps_a_branch() {
    let mut buffer = Buffer::new("");
    let first = append(&mut buffer, "a");
    buffer.undo(user).unwrap();
    let second = append(&mut buffer, "b");
    // Redo has nothing, as before branches were kept.
    assert_eq!(buffer.redo(user), Ok(None));
    assert_eq!(buffer.text().to_string(), "b");

    let tree = buffer.undo_tree(&Origin::User);
    assert_eq!(shape(&tree), [(1, 0), (2, 0)]);
    assert_eq!(tree.current, 2);
    assert_eq!(tree.redo, None);
    let ids: Vec<TransactionId> = tree.nodes.iter().map(|node| node.transaction).collect();
    assert_eq!(ids, [first, second]);
    // Undoing the new change, redo takes it back, not the abandoned one.
    buffer.undo(user).unwrap();
    assert_eq!(buffer.undo_tree(&Origin::User).redo, Some(2));
    assert_eq!(buffer.redo(user), Ok(Some(second)));
    // history_times lists only the current branch.
    let times: Vec<TransactionId> = (buffer.history_times(user).into_iter())
        .map(|time| time.transaction)
        .collect();
    assert_eq!(times, [second]);
}

#[test]
fn change_numbers_times_and_sizes() {
    let now = Arc::new(AtomicU64::new(1_000));
    let mut buffer = Buffer::new("hello world");
    let clock = now.clone();
    buffer.set_clock(move || clock.load(Ordering::Relaxed));

    // An AI's changes are numbered in its own tree.
    let ai = Origin::Ai {
        agent: "agent".into(),
        session: "s".into(),
    };
    buffer.edit([(11..11, "#")], ai.clone()).unwrap();
    buffer.edit([(0..5, "HEY")], Origin::User).unwrap(); // 1: -5 +3
    now.store(2_000, Ordering::Relaxed);
    buffer.start_transaction(Origin::User);
    buffer.edit([(0..0, "<<")], Origin::User); // 2: +2
    now.store(2_500, Ordering::Relaxed);
    buffer.edit([(5..6, "")], Origin::User); // 2: -1
    buffer.end_transaction();
    now.store(3_000, Ordering::Relaxed);
    buffer.undo(user).unwrap();
    buffer.undo(user).unwrap();
    buffer.edit([(0..0, "x")], Origin::User).unwrap(); // 3: +1

    let tree = buffer.undo_tree(&Origin::User);
    let sizes: Vec<(u64, u64, u64, usize, usize)> = (tree.nodes.iter())
        .map(|n| (n.seq, n.parent, n.at_unix_ms, n.inserted, n.removed))
        .collect();
    assert_eq!(
        sizes,
        [
            (1, 0, 1_000, 3, 5),
            (2, 1, 2_000, 2, 1),
            (3, 0, 3_000, 1, 0)
        ]
    );
    assert_eq!((tree.current, tree.last), (3, 3));
    assert_eq!(shape(&buffer.undo_tree(&ai)), [(1, 0)]);

    // Numbers are never reused, even once the limit drops their nodes.
    buffer.set_history_limit(0);
    let tree = buffer.undo_tree(&Origin::User);
    assert_eq!(shape(&tree), [(3, 0)]);
    assert_eq!(tree.dropped, 2);
    buffer.edit([(0..0, "y")], Origin::User).unwrap();
    let tree = buffer.undo_tree(&Origin::User);
    assert_eq!(shape(&tree), [(4, 0)]);
    assert_eq!(tree.last, 4);
}

#[test]
fn saves_are_marked_on_any_node() {
    let mut buffer = Buffer::new("");
    buffer.did_save(); // 1, at the root
    let a = append(&mut buffer, "a");
    buffer.did_save(); // 2, at 1
    buffer.did_save(); // 3, at 1
    buffer.undo(user).unwrap();
    append(&mut buffer, "b");
    buffer.did_save(); // 4, at 2
    let snapshot = buffer.save_snapshot();
    append(&mut buffer, "c");
    buffer.did_save_snapshot(&snapshot, None); // 5, at 2, as snapshotted

    let tree = buffer.undo_tree(&Origin::User);
    assert_eq!(tree.root_saves, [1]);
    let saves: Vec<(u64, Vec<u64>)> = (tree.nodes.iter())
        .map(|node| (node.seq, node.saves.clone()))
        .collect();
    assert_eq!(saves, [(1, vec![2, 3]), (2, vec![4, 5]), (3, vec![])]);
    // The abandoned branch's saves aren't reachable by undo and redo, so
    // history_writes leaves them out, as it did when redos were discarded.
    let writes: Vec<u64> = (buffer.history_writes(user).into_iter())
        .map(|write| write.number)
        .collect();
    assert_eq!(writes, [1, 4, 5]);
    // Walked back to, the branch's saves count again.
    buffer.undo_to(&Origin::User, 1).unwrap().unwrap();
    let writes: Vec<(u64, Option<TransactionId>)> = (buffer.history_writes(user).into_iter())
        .map(|write| (write.number, write.transaction))
        .collect();
    assert_eq!(writes, [(1, None), (2, Some(a)), (3, Some(a))]);
}

#[test]
fn redo_branch_only_from_its_fork() {
    let mut buffer = Buffer::new("");
    let a = append(&mut buffer, "a");
    buffer.undo(user).unwrap();
    append(&mut buffer, "b");
    // 1 hangs from the root, not from 2.
    assert_eq!(
        buffer.set_redo_branch(&Origin::User, 1),
        Err(BranchError::NotAChild(1))
    );
    assert_eq!(
        BranchError::NotAChild(1).to_string(),
        "change 1 isn't an undone change made from the current state"
    );
    buffer.undo(user).unwrap();
    let (version, revision) = (buffer.version(), buffer.history_revision());
    assert_eq!(buffer.set_redo_branch(&Origin::User, 1), Ok(()));
    assert_eq!(buffer.text().to_string(), "");
    assert_eq!(buffer.version(), version);
    assert!(buffer.history_revision() > revision);
    assert_eq!(buffer.undo_tree(&Origin::User).redo, Some(1));
    // Neither a missing change nor the root is a child.
    for seq in [0, 3] {
        assert_eq!(
            buffer.set_redo_branch(&Origin::User, seq),
            Err(BranchError::NotAChild(seq))
        );
    }
    assert_eq!(buffer.redo(user), Ok(Some(a)));
    assert_eq!(buffer.text().to_string(), "a");
    // An applied change isn't a redo branch.
    assert_eq!(
        buffer.set_redo_branch(&Origin::User, 1),
        Err(BranchError::NotAChild(1))
    );
}

#[test]
fn undo_to_then_undo_and_redo_walk_that_branch() {
    let mut buffer = Buffer::new("");
    let a = append(&mut buffer, "a"); // 1
    let b = append(&mut buffer, "b"); // 2
    buffer.undo(user).unwrap();
    buffer.undo(user).unwrap();
    let c = append(&mut buffer, "c"); // 3
    let d = append(&mut buffer, "d"); // 4
    assert_eq!(
        shape(&buffer.undo_tree(&Origin::User)),
        [(1, 0), (2, 1), (3, 0), (4, 3)]
    );

    assert_eq!(
        buffer
            .text_at(&Origin::User, 2)
            .unwrap()
            .unwrap()
            .to_string(),
        "ab"
    );
    assert_eq!(
        buffer
            .text_at(&Origin::User, 0)
            .unwrap()
            .unwrap()
            .to_string(),
        ""
    );
    assert!(buffer.text_at(&Origin::User, 5).unwrap().is_none());
    assert_eq!(buffer.text().to_string(), "cd");

    let steps = buffer.undo_to(&Origin::User, 2).unwrap().unwrap();
    assert_eq!(
        steps,
        [
            (d, EditKind::Undo),
            (c, EditKind::Undo),
            (a, EditKind::Redo),
            (b, EditKind::Redo)
        ]
    );
    assert_eq!(buffer.text().to_string(), "ab");
    assert_eq!(buffer.undo_tree(&Origin::User).current, 2);
    assert_eq!(buffer.undo(user), Ok(Some(b)));
    assert_eq!(buffer.undo(user), Ok(Some(a)));
    assert_eq!(buffer.undo(user), Ok(None));
    assert_eq!(buffer.redo(user), Ok(Some(a)));
    assert_eq!(buffer.redo(user), Ok(Some(b)));
    assert_eq!(buffer.redo(user), Ok(None));

    // Partway down the other branch, and back up.
    assert_eq!(buffer.undo_to(&Origin::User, 3).unwrap().unwrap().len(), 3);
    assert_eq!(buffer.text().to_string(), "c");
    assert_eq!(buffer.redo(user), Ok(Some(d)));
    assert_eq!(buffer.undo_to(&Origin::User, 4).unwrap(), Some(vec![]));
    assert_eq!(buffer.undo_to(&Origin::User, 0).unwrap().unwrap().len(), 2);
    assert_eq!(buffer.redo(user), Ok(Some(c)));
    assert_eq!(buffer.undo_to(&Origin::User, 9), Ok(None));
}

#[test]
fn a_conflicting_undo_to_changes_nothing() {
    let ai = Origin::Ai {
        agent: "agent".into(),
        session: "s".into(),
    };
    let mut buffer = Buffer::new("");
    append(&mut buffer, "hello"); // 1
    buffer.undo(user).unwrap();
    let world = append(&mut buffer, "world"); // 2
    // The AI edits inside the user's second change, so undoing it would
    // clobber that.
    buffer.edit([(1..3, "OR")], ai.clone()).unwrap();
    let events = buffer.subscribe();
    let (text, version, revision) = (
        buffer.text().to_string(),
        buffer.version(),
        buffer.history_revision(),
    );
    let tree = buffer.undo_tree(&Origin::User);

    assert_eq!(
        buffer.undo_to(&Origin::User, 1),
        Err(UndoError::Conflict(world))
    );
    assert!(matches!(
        buffer.text_at(&Origin::User, 1),
        Err(UndoError::Conflict(id)) if id == world
    ));
    assert_eq!(buffer.text().to_string(), text);
    assert_eq!(buffer.version(), version);
    assert_eq!(buffer.history_revision(), revision);
    assert_eq!(buffer.undo_tree(&Origin::User), tree);
    assert!(events.drain().is_empty());

    // Once the AI's edit is undone, the walk goes through.
    buffer.undo(|origin| origin.is_ai()).unwrap().unwrap();
    buffer.undo_to(&Origin::User, 1).unwrap().unwrap();
    assert_eq!(buffer.text().to_string(), "hello");
}

#[test]
fn edit_in_makes_a_node_of_an_empty_transaction() {
    let mut buffer = Buffer::new("ab");
    let t = buffer.start_transaction(Origin::User);
    buffer.edit_in(t, [(1..1, "X")]).unwrap().unwrap();
    assert_eq!(buffer.end_transaction(), Some(t));
    let tree = buffer.undo_tree(&Origin::User);
    assert_eq!(shape(&tree), [(1, 0)]);
    assert_eq!((tree.current, tree.nodes[0].transaction), (1, t));
    let at_root = buffer.text_at(&Origin::User, 0).unwrap().unwrap();
    assert_eq!(at_root.to_string(), "ab");

    let steps = buffer.undo_to(&Origin::User, 0).unwrap().unwrap();
    assert_eq!(steps, [(t, EditKind::Undo)]);
    assert_eq!(buffer.text().to_string(), "ab");
    assert_eq!(buffer.undo_tree(&Origin::User).redo, Some(1));
    assert_eq!(buffer.redo(user), Ok(Some(t)));
    assert_eq!(buffer.text().to_string(), "aXb");
}

#[test]
fn a_conflicting_undo_to_leaves_an_open_transaction_and_the_limit_alone() {
    let ai = Origin::Ai {
        agent: "agent".into(),
        session: "s".into(),
    };
    let mut buffer = Buffer::new("");
    append(&mut buffer, "hello"); // 1
    buffer.undo(user).unwrap();
    let world = append(&mut buffer, "world"); // 2
    buffer.edit([(1..3, "OR")], ai).unwrap();
    // An open transaction takes the history over the limit; closing it
    // would trim, dropping the abandoned node 1.
    buffer.set_history_limit(buffer.history_bytes(&Origin::User) + 64);
    let t = buffer.start_transaction(Origin::User);
    append(&mut buffer, &"x".repeat(4096)); // 3
    assert!(buffer.history_bytes(&Origin::User) > buffer.history_limit());
    let (revision, bytes) = (
        buffer.history_revision(),
        buffer.history_bytes(&Origin::User),
    );
    let tree = buffer.undo_tree(&Origin::User);

    assert_eq!(
        buffer.undo_to(&Origin::User, 1),
        Err(UndoError::Conflict(world))
    );
    assert!(matches!(
        buffer.begin_undo_to(&Origin::User, 1),
        Err(UndoError::Conflict(id)) if id == world
    ));
    assert_eq!(buffer.open_transaction(), Some(t));
    assert_eq!(buffer.history_revision(), revision);
    assert_eq!(buffer.history_bytes(&Origin::User), bytes);
    assert_eq!(buffer.undo_tree(&Origin::User), tree);

    // A walk that goes through closes it, and the limit applies after.
    let steps = buffer.undo_to(&Origin::User, 2).unwrap().unwrap();
    assert_eq!(steps, [(t, EditKind::Undo)]);
    assert_eq!(buffer.open_transaction(), None);
    assert_eq!(buffer.text().to_string(), "wORld");
    assert_eq!(shape(&buffer.undo_tree(&Origin::User)), [(3, 0)]);
}

#[test]
fn a_save_leaves_its_node_once_the_state_gains_a_batch() {
    let mut buffer = Buffer::new("");
    buffer.start_transaction(Origin::User);
    let first = append(&mut buffer, "a"); // 1
    buffer.did_save(); // 1: the text was "a", node 1's state is "ab"
    append(&mut buffer, "b");
    buffer.end_transaction();
    append(&mut buffer, "c"); // 2
    buffer.did_save(); // 2, at 2
    let saves = |buffer: &Buffer| -> Vec<(u64, Vec<u64>)> {
        (buffer.undo_tree(&Origin::User).nodes.iter())
            .map(|node| (node.seq, node.saves.clone()))
            .collect()
    };
    assert_eq!(saves(&buffer), [(1, vec![]), (2, vec![2])]);

    // A snapshot written after its state changed isn't at any node, and a
    // batch on an ancestor moves every save below it off its node.
    let snapshot = buffer.save_snapshot();
    buffer.edit_in(first, [(0..0, ">")]).unwrap().unwrap();
    buffer.did_save_snapshot(&snapshot, None); // 3
    assert_eq!(saves(&buffer), [(1, vec![]), (2, vec![])]);
    buffer.did_save(); // 4
    assert_eq!(saves(&buffer), [(1, vec![]), (2, vec![4])]);
}
