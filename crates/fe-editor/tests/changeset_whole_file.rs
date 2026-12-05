//! `Changeset`'s whole-file changes, for every lane
//! (`docs/designs/agent-lanes.md` § New and deleted files): a new file and a
//! deletion each carry a precondition checked as the changeset is listed and
//! again at accept.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use fe_buffer::{Buffer, BufferId, Origin};
use fe_editor::{BufferSet, Changeset, ChangesetError, Counts, RevertOutcome, changeset::FileNow};

/// The user's files: on disk, and as buffers.
#[derive(Default)]
struct Tree {
    disk: HashMap<PathBuf, String>,
    buffers: HashMap<BufferId, (PathBuf, Buffer)>,
}

impl BufferSet for Tree {
    fn buffer_mut(&mut self, id: BufferId) -> Option<&mut Buffer> {
        self.buffers.get_mut(&id).map(|(_, buffer)| buffer)
    }

    fn create(&mut self, path: &Path, text: &str) -> Option<BufferId> {
        let buffer = Buffer::new(text);
        let id = buffer.id();
        self.buffers.insert(id, (path.to_owned(), buffer));
        Some(id)
    }

    fn file_now(&mut self, path: &Path) -> FileNow {
        let buffer = (self.buffers.values()).find(|(held, _)| held == path);
        match (buffer, self.disk.get(path)) {
            (Some((_, buffer)), _) => FileNow::Text(buffer.text().to_string()),
            (None, Some(text)) => FileNow::Text(text.clone()),
            (None, None) => FileNow::Absent,
        }
    }

    fn delete(&mut self, path: &Path) -> bool {
        self.disk.remove(path).is_some()
    }
}

fn ai() -> Origin {
    Origin::Ai {
        agent: "acp.claude-agent".into(),
        session: "s".into(),
    }
}

fn counts(cs: &mut Changeset, tree: &mut Tree, path: &str) -> Counts {
    let entry = (cs.files(tree).into_iter())
        .find(|entry| entry.path == Path::new(path))
        .unwrap();
    entry.counts
}

fn stale() -> Counts {
    Counts {
        hunks: 1,
        stale: 1,
        ..Counts::default()
    }
}

fn conflict(path: &str) -> ChangesetError {
    ChangesetError::Conflict { path: path.into() }
}

#[test]
fn a_new_file_whose_path_the_user_made_is_stale_and_can_only_be_rejected() {
    let mut tree = Tree::default();
    let mut cs = Changeset::new("turn", ai());
    cs.add_new_file("new.rs", "fn lane() {}\n");
    cs.add_new_file("free.rs", "fn free() {}\n");
    assert_eq!(counts(&mut cs, &mut tree, "new.rs").pending, 1);

    // The user makes the file meanwhile (add/add): the next listing finds
    // it, and it stays stale even once the file is gone again.
    tree.disk.insert("new.rs".into(), "fn mine() {}\n".into());
    assert_eq!(counts(&mut cs, &mut tree, "new.rs"), stale());
    tree.disk.clear();
    assert_eq!(
        cs.accept_file(&mut tree, Path::new("new.rs")),
        Err(conflict("new.rs"))
    );
    assert!(tree.buffers.is_empty(), "no second buffer is made");
    assert!(!cs.is_resolved());

    // A path the user made as an unsaved buffer counts, checked at accept.
    tree.create(Path::new("free.rs"), "");
    assert_eq!(
        cs.accept_file(&mut tree, Path::new("free.rs")),
        Err(conflict("free.rs"))
    );
    assert_eq!(tree.buffers.len(), 1);

    cs.reject_file(&mut tree, Path::new("new.rs")).unwrap();
    cs.reject_file(&mut tree, Path::new("free.rs")).unwrap();
    assert!(cs.is_resolved());
    assert_eq!(counts(&mut cs, &mut tree, "new.rs").rejected, 1);
}

#[test]
fn a_deletion_of_a_file_the_user_edited_is_stale() {
    let mut tree = Tree::default();
    tree.disk.insert("old.rs".into(), "fn old() {}\n".into());
    let mut cs = Changeset::new("turn", ai());
    cs.add_deleted_file("old.rs", "fn old() {}\n");
    let entry = cs.files(&mut tree).remove(0);
    assert!(entry.is_deleted && !entry.is_new);
    assert_eq!(entry.counts.pending, 1);
    assert_eq!(
        cs.deleted_file_text(Path::new("old.rs")),
        Some("fn old() {}\n")
    );

    // Edited in a buffer, unsaved (delete/modify): stale, nothing deleted.
    let id = tree.create(Path::new("old.rs"), "fn old() {}\n").unwrap();
    let buffer = tree.buffer_mut(id).unwrap();
    buffer.edit([(0..0, "// mine\n")], Origin::User);
    assert_eq!(cs.accept_all(&mut tree)[0].1, Err(conflict("old.rs")));
    assert!(tree.disk.contains_key(Path::new("old.rs")));
    assert_eq!(counts(&mut cs, &mut tree, "old.rs"), stale());
    cs.reject_all(&mut tree);
    assert!(cs.is_resolved());
}

#[test]
fn a_deletion_whose_text_holds_deletes_the_file_and_reverts_as_a_buffer() {
    let mut tree = Tree::default();
    // Line endings are compared as a buffer reads them.
    tree.disk.insert("old.rs".into(), "fn old() {}\r\n".into());
    let mut cs = Changeset::new("turn", ai());
    cs.add_deleted_file("old.rs", "fn old() {}\n");
    assert_eq!(
        cs.accept_file(&mut tree, Path::new("old.rs")),
        Ok(Vec::new())
    );
    assert!(tree.disk.is_empty());
    assert_eq!(counts(&mut cs, &mut tree, "old.rs").accepted, 1);
    assert!(cs.is_resolved());

    // Revert Turn brings it back as a buffer holding its text, unsaved.
    assert_eq!(
        cs.revert(&mut tree),
        vec![RevertOutcome::Reverted {
            path: "old.rs".into(),
            reapplied: false,
        }]
    );
    let (_, (path, buffer)) = tree.buffers.iter().next().unwrap();
    assert_eq!(
        (path.as_path(), buffer.text().to_string()),
        (Path::new("old.rs"), "fn old() {}\n".into())
    );
    assert_eq!(counts(&mut cs, &mut tree, "old.rs").pending, 1);
}

#[test]
fn a_deletion_of_a_file_already_deleted_is_accepted_changing_nothing() {
    let mut tree = Tree::default();
    let mut cs = Changeset::new("turn", ai());
    cs.add_deleted_file("gone.rs", "fn gone() {}\n");
    // Still pending until decided: a buffer for the path could come back.
    assert_eq!(counts(&mut cs, &mut tree, "gone.rs").pending, 1);
    assert_eq!(
        cs.accept_file(&mut tree, Path::new("gone.rs")),
        Ok(Vec::new())
    );
    assert!(cs.is_resolved());
    assert_eq!(counts(&mut cs, &mut tree, "gone.rs").accepted, 1);
    // Nothing was done, so there is nothing to revert.
    assert!(cs.revert(&mut tree).is_empty());
    assert!(tree.buffers.is_empty());
}

#[test]
fn reverting_a_deletion_leaves_a_path_the_user_filled_again() {
    let accepted = |tree: &mut Tree| {
        tree.disk.insert("old.rs".into(), "fn old() {}\n".into());
        let mut cs = Changeset::new("turn", ai());
        cs.add_deleted_file("old.rs", "fn old() {}\n");
        assert_eq!(cs.accept_file(tree, Path::new("old.rs")), Ok(Vec::new()));
        cs
    };
    let conflict = vec![RevertOutcome::Conflict {
        path: "old.rs".into(),
    }];

    // Made again on disk, with the user's text: a conflict, nothing made.
    let mut tree = Tree::default();
    let mut cs = accepted(&mut tree);
    tree.disk.insert("old.rs".into(), "fn mine() {}\n".into());
    assert_eq!(cs.revert(&mut tree), conflict);
    assert!(tree.buffers.is_empty());
    assert_eq!(counts(&mut cs, &mut tree, "old.rs").accepted, 1);

    // Made again as an unsaved buffer: no second buffer over it.
    let mut tree = Tree::default();
    let mut cs = accepted(&mut tree);
    tree.create(Path::new("old.rs"), "fn mine() {}\n");
    assert_eq!(cs.revert(&mut tree), conflict);
    assert_eq!(tree.buffers.len(), 1);

    // Back from the Trash with the deleted text: reverted, nothing made.
    let mut tree = Tree::default();
    let mut cs = accepted(&mut tree);
    tree.disk.insert("old.rs".into(), "fn old() {}\n".into());
    let reverted = RevertOutcome::Reverted {
        path: "old.rs".into(),
        reapplied: false,
    };
    assert_eq!(cs.revert(&mut tree), vec![reverted]);
    assert!(tree.buffers.is_empty());
    assert_eq!(counts(&mut cs, &mut tree, "old.rs").pending, 1);
}
