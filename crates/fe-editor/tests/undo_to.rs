//! `EditorModel::undo_to`: walking the buffer's undo tree a step at a time.

use fe_buffer::{Buffer, EditKind, Origin, ResolvedSelection, UndoError};
use fe_editor::EditorModel;

fn caret(model: &mut EditorModel, at: usize) {
    model.set_selections([ResolvedSelection {
        range: at..at,
        reversed: false,
    }]);
}

fn type_at(model: &mut EditorModel, at: usize, text: &str) {
    caret(model, at);
    model.insert(text);
}

/// Two branches off the start: "one " then " two" (1, 2), undone, then
/// "three " then "!" (3, 4).
fn branched() -> EditorModel {
    let mut model = EditorModel::new(Buffer::new("start\nend\n"), None);
    type_at(&mut model, 0, "one ");
    type_at(&mut model, 9, " two");
    model.undo().unwrap().unwrap();
    model.undo().unwrap().unwrap();
    type_at(&mut model, 6, "three ");
    type_at(&mut model, 3, "!");
    let tree = model.buffer().undo_tree(&Origin::User);
    let shape: Vec<(u64, u64)> = tree.nodes.iter().map(|n| (n.seq, n.parent)).collect();
    assert_eq!(shape, [(1, 0), (2, 1), (3, 0), (4, 3)]);
    assert_eq!(tree.current, 4);
    model
}

/// What the same walk does through undo, set_redo_branch and redo.
fn stepped(model: &mut EditorModel, undos: usize, redos: &[u64]) {
    for _ in 0..undos {
        model.undo().unwrap().unwrap();
    }
    for &child in redos {
        model
            .buffer_mut()
            .set_redo_branch(&Origin::User, child)
            .unwrap();
        model.redo().unwrap().unwrap();
    }
}

#[test]
fn carets_land_as_the_last_step_would() {
    // (target, undos, redos)
    let walks: [(u64, usize, &[u64]); 4] = [
        (2, 2, &[1, 2]), // across to the other branch: the last step a redo
        (0, 2, &[]),     // up to the root: the last step an undo
        (3, 1, &[]),
        (1, 2, &[1]),
    ];
    for (target, undos, redos) in walks {
        let mut walked = branched();
        let steps = walked.undo_to(target).unwrap().unwrap();
        let kinds: Vec<EditKind> = steps.iter().map(|(_, kind)| *kind).collect();
        let expected: Vec<EditKind> = (std::iter::repeat_n(EditKind::Undo, undos))
            .chain(std::iter::repeat_n(EditKind::Redo, redos.len()))
            .collect();
        assert_eq!(kinds, expected, "to {target}");

        let mut by_hand = branched();
        stepped(&mut by_hand, undos, redos);
        assert_eq!(walked.text().to_string(), by_hand.text().to_string());
        assert_eq!(walked.selections(), by_hand.selections(), "to {target}");
        assert_eq!(walked.buffer().undo_tree(&Origin::User).current, target);
    }

    // The walk's branch is the one undo and redo follow after.
    let mut model = branched();
    model.undo_to(2).unwrap().unwrap();
    assert_eq!(model.text().to_string(), "one start two\nend\n");
    model.undo().unwrap().unwrap();
    model.undo().unwrap().unwrap();
    model.redo().unwrap().unwrap();
    assert_eq!(model.text().to_string(), "one start\nend\n");
    assert_eq!(model.undo_to(9), Ok(None));
}

#[test]
fn a_conflict_leaves_the_editor_as_it_was() {
    let mut model = EditorModel::new(Buffer::new("start\n"), None);
    type_at(&mut model, 0, "hello ");
    model.undo().unwrap().unwrap();
    type_at(&mut model, 0, "world ");
    // Another origin edits inside the user's second change.
    let ai = Origin::Ai {
        agent: "agent".into(),
        session: "s1".into(),
    };
    model.buffer_mut().edit([(1..3, "OR")], ai);
    caret(&mut model, 2);
    let text = model.text().to_string();
    let selections = model.selections();
    let revision = model.buffer().history_revision();
    let tree = model.buffer().undo_tree(&Origin::User);

    let refused = model.undo_to(1);
    assert!(
        matches!(refused, Err(UndoError::Conflict(_))),
        "{refused:?}"
    );
    assert_eq!(model.text().to_string(), text);
    assert_eq!(model.selections(), selections);
    assert_eq!(model.buffer().history_revision(), revision);
    assert_eq!(model.buffer().undo_tree(&Origin::User), tree);
}

#[test]
fn a_conflict_leaves_typing_and_an_open_transaction_as_they_were() {
    let mut model = EditorModel::new(Buffer::new("start\n"), None);
    type_at(&mut model, 0, "hello ");
    model.undo().unwrap().unwrap();
    type_at(&mut model, 0, "world ");
    let ai = Origin::Ai {
        agent: "agent".into(),
        session: "s1".into(),
    };
    model.buffer_mut().edit([(1..3, "OR")], ai);
    let t = model.buffer_mut().start_transaction(Origin::User);
    type_at(&mut model, 12, "a");
    let nodes = model.buffer().undo_tree(&Origin::User).nodes.len();

    assert!(matches!(model.undo_to(1), Err(UndoError::Conflict(_))));
    assert_eq!(model.buffer().open_transaction(), Some(t));
    // Typing goes on into the same transaction.
    model.insert("b");
    assert_eq!(model.buffer().open_transaction(), Some(t));
    assert_eq!(model.buffer().undo_tree(&Origin::User).nodes.len(), nodes);
    assert_eq!(model.text().to_string(), "wORld start\nab");
}

#[test]
fn a_walk_applies_the_history_limit_once_it_is_done() {
    let mut model = branched();
    let limit = model.buffer().history_bytes(&Origin::User) + 64;
    model.buffer_mut().set_history_limit(limit);
    // An open transaction takes the history over the limit; the walk
    // closes it, and the limit then drops the abandoned branch.
    let t = model.buffer_mut().start_transaction(Origin::User);
    let end = model.text().len();
    type_at(&mut model, end, &"x".repeat(4096));
    assert!(model.buffer().history_bytes(&Origin::User) > limit);

    let steps = model.undo_to(4).unwrap().unwrap();
    assert_eq!(steps.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [t]);
    assert_eq!(model.buffer().open_transaction(), None);
    // Abandoned leaves first, then the current branch's oldest; the
    // newest, t, stays however large.
    let tree = model.buffer().undo_tree(&Origin::User);
    assert_eq!(
        tree.nodes.iter().map(|n| n.seq).collect::<Vec<_>>(),
        [5],
        "{tree:?}"
    );
    assert_eq!(tree.redo, Some(5));
    assert_eq!(
        model.text().to_string(),
        "sta!rt
three end
"
    );
}
