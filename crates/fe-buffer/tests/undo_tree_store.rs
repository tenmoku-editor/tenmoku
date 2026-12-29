//! Persistent undo trees: `Buffer::export_undo` and `import_undo` carrying
//! the user's whole undo tree, and `UndoStore` keeping it in a `.undotree`
//! beside the v1 `.undo`, which stays as 0.4.0-preview.1 reads and writes it.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

use fe_buffer::{
    Buffer, HistoryWrite, LineEnding, Origin, UndoRecord, UndoStore, UndoTree, UndoTreeRecord,
    undo_store::{MAX_BYTES, MAX_ENTRIES},
};

fn user(origin: &Origin) -> bool {
    *origin == Origin::User
}

fn ai() -> Origin {
    Origin::Ai {
        agent: "agent".into(),
        session: "session".into(),
    }
}

fn text(buffer: &Buffer) -> String {
    buffer.text().to_string()
}

/// The texts `u` steps back through, until there's nothing to undo, then
/// `<C-r>` forward, until there's nothing to redo.
fn walk(buffer: &mut Buffer) -> (Vec<String>, Vec<String>) {
    let mut back = Vec::new();
    while buffer.undo(user).unwrap().is_some() {
        back.push(text(buffer));
    }
    let mut forward = Vec::new();
    while buffer.redo(user).unwrap().is_some() {
        forward.push(text(buffer));
    }
    (back, forward)
}

/// The text and line ending after each `u`, until there's nothing to undo,
/// then each `<C-r>`, until there's nothing to redo.
fn walk_line_endings(buffer: &mut Buffer) -> Vec<(String, LineEnding)> {
    let mut steps = Vec::new();
    while buffer.undo(user).unwrap().is_some() {
        steps.push((text(buffer), buffer.line_ending()));
    }
    while buffer.redo(user).unwrap().is_some() {
        steps.push((text(buffer), buffer.line_ending()));
    }
    steps
}

fn text_at(buffer: &Buffer, seq: u64) -> String {
    let text = buffer.text_at(&Origin::User, seq).unwrap();
    text.expect("a state of the tree").to_string()
}

/// The tree's nodes as (seq, parent, with, time).
fn full_shape(tree: &UndoTree) -> Vec<(u64, u64, Vec<u64>, u64)> {
    (tree.nodes.iter())
        .map(|node| (node.seq, node.parent, node.with.clone(), node.at_unix_ms))
        .collect()
}

/// The record's tree's nodes as (seq, parent), in the history's order.
fn record_shape(record: &UndoRecord) -> Vec<(u64, u64)> {
    let tree = record.tree.as_ref().expect("a tree");
    (tree.nodes.iter())
        .map(|node| (node.seq, node.parent))
        .collect()
}

/// `buffer`'s record through a store and into a fresh buffer holding its
/// text, which must have the same user tree: each node's number, parent,
/// `with` nodes and time, the current state, redo and last number, every
/// state's text and the line ending; exported again, the same record; and
/// `u` and `<C-r>` walking both alike. Returns the record.
fn round_trip(buffer: &mut Buffer) -> UndoRecord {
    let record = buffer.export_undo().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let path = dir.path().join("a.txt");
    store.write(&path, &record).unwrap();
    let read = store.read(&path).unwrap().unwrap();
    assert_eq!(read, record);
    let mut imported = Buffer::new(&text(buffer));
    imported.set_line_ending(buffer.line_ending());
    imported.import_undo(read).unwrap();
    let (ours, theirs) = (
        buffer.undo_tree(&Origin::User),
        imported.undo_tree(&Origin::User),
    );
    assert_eq!(full_shape(&theirs), full_shape(&ours));
    assert_eq!(
        (theirs.current, theirs.redo, theirs.last),
        (ours.current, ours.redo, ours.last)
    );
    assert_eq!(imported.line_ending(), buffer.line_ending());
    for seq in std::iter::once(0).chain(ours.nodes.iter().map(|node| node.seq)) {
        assert_eq!(text_at(&imported, seq), text_at(buffer, seq), "state {seq}");
    }
    // Exported again, the same tree. (Its entries can be more: another
    // origin's change ends the user's run in `buffer`, but not in a buffer
    // that never had it.)
    assert_eq!(
        imported.export_undo().unwrap().tree,
        record.tree,
        "exported again"
    );
    assert_eq!(walk_line_endings(&mut imported), walk_line_endings(buffer));
    record
}

/// A buffer holding `start` whose clock reads the returned time.
fn clocked(start: &str) -> (Buffer, Arc<AtomicU64>) {
    let now = Arc::new(AtomicU64::new(0));
    let mut buffer = Buffer::new(start);
    let clock = now.clone();
    buffer.set_clock(move || clock.load(Ordering::Relaxed));
    (buffer, now)
}

/// Appends `text` as the user, at the time `at`.
fn append(buffer: &mut Buffer, now: &AtomicU64, at: u64, text: &str) {
    now.store(at, Ordering::Relaxed);
    let end = buffer.len();
    buffer.edit([(end..end, text)], Origin::User).unwrap();
}

/// The tree's nodes as (seq, parent, time).
fn shape(tree: &UndoTree) -> Vec<(u64, u64, u64)> {
    (tree.nodes.iter())
        .map(|node| (node.seq, node.parent, node.at_unix_ms))
        .collect()
}

fn store_in(dir: &Path) -> UndoStore {
    UndoStore::new(dir.join("undo"))
}

/// The record a reopened file reads, imported into a buffer holding the
/// text it ends at.
fn reopened(record: UndoRecord, text: &str) -> Buffer {
    let mut buffer = Buffer::new(text);
    buffer.import_undo(record).unwrap();
    buffer
}

/// Where the fixture's history was written from by the base build.
#[cfg(unix)]
const FIXTURE_PATH: &str = "/fixture/undo_v1/main.rs";
/// The fixture's text, and the texts `u` then `<C-r>` stepped through on
/// the base build (see the README beside it).
#[cfg(unix)]
const FIXTURE_TEXT: &str = "fn main() {\n    let a = 1;\n}\n    bé;\n";
#[cfg(unix)]
const FIXTURE_BACK: [&str; 2] = ["fn main() {\n    let a = 1;\n}\n", "fn main() {}\n"];
#[cfg(unix)]
const FIXTURE_FORWARD: [&str; 4] = [
    "fn main() {\n    let a = 1;\n}\n",
    "fn main() {\n    let a = 1;\n}\n    bé;\n",
    "fn start() {\n    let a = 2;\n}\n    bé;\n",
    " start() {\n    let a = 2;\n}\n    bé;\n",
];
#[cfg(unix)]
const FIXTURE_TIMES: [u64; 4] = [
    1_767_225_600_000,
    1_767_225_601_000,
    1_767_225_602_000,
    1_767_225_603_000,
];

#[cfg(unix)]
fn fixture_bytes() -> Vec<u8> {
    fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/undo_v1/main.rs.undo"))
        .unwrap()
}

/// The fixture's history, made as the base build made it.
#[cfg(unix)]
fn fixture_buffer() -> Buffer {
    let (mut buffer, now) = clocked("fn main() {}\n");
    now.store(FIXTURE_TIMES[0], Ordering::Relaxed);
    buffer.edit([(11..11, "\n    let a = 1;\n")], Origin::User);
    now.store(FIXTURE_TIMES[1], Ordering::Relaxed);
    buffer.start_transaction(Origin::User);
    buffer.edit([(29..29, "    ")], Origin::User);
    buffer.edit([(33..33, "b")], Origin::User);
    buffer.edit([(34..34, "é;\n")], Origin::User);
    buffer.end_transaction();
    now.store(FIXTURE_TIMES[2], Ordering::Relaxed);
    buffer.edit([(3..7, "start"), (24..25, "2")], Origin::User);
    now.store(FIXTURE_TIMES[3], Ordering::Relaxed);
    buffer.edit([(0..2, "")], Origin::User);
    buffer.undo(user).unwrap();
    buffer.undo(user).unwrap();
    buffer
}

/// A history with an abandoned branch, and its twin with the current
/// branch only, made at the same times: "one " (1), "two " (2), undone,
/// then "deux " (3) and "three " (4), undone, so 2 hangs from 1 abandoned.
fn branched_and_twin() -> (Buffer, Buffer) {
    let (mut branched, now) = clocked("");
    append(&mut branched, &now, 1_000, "one ");
    append(&mut branched, &now, 2_000, "two ");
    branched.undo(user).unwrap();
    append(&mut branched, &now, 3_000, "deux ");
    append(&mut branched, &now, 4_000, "three ");
    branched.undo(user).unwrap();

    let (mut twin, now) = clocked("");
    append(&mut twin, &now, 1_000, "one ");
    append(&mut twin, &now, 3_000, "deux ");
    append(&mut twin, &now, 4_000, "three ");
    twin.undo(user).unwrap();
    assert_eq!(text(&branched), text(&twin));
    (branched, twin)
}

/// Writes `bytes` as the `.undo` of `path`, as a build that knows only
/// that file would.
fn write_v1(store: &UndoStore, path: &Path, bytes: &[u8]) {
    fs::create_dir_all(store.dir()).unwrap();
    fs::write(store.file_of(path).unwrap(), bytes).unwrap();
}

/// The `.undo` bytes this build writes for `record` as `path`'s.
fn undo_bytes(record: &UndoRecord, path: &Path) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    store.write(path, record).unwrap();
    fs::read(store.file_of(path).unwrap()).unwrap()
}

#[cfg(unix)]
#[test]
fn a_v1_record_from_the_base_build_loads() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let path = Path::new(FIXTURE_PATH);
    write_v1(&store, path, &fixture_bytes());

    let record = store.read(path).unwrap().expect("the fixture reads");
    assert_eq!(record.tree, None, "a v1 record is one branch");
    assert_eq!(record.entries.len(), 4);
    let mut buffer = reopened(record, FIXTURE_TEXT);
    let tree = buffer.undo_tree(&Origin::User);
    assert_eq!(
        shape(&tree),
        [
            (1, 0, FIXTURE_TIMES[0]),
            (2, 1, FIXTURE_TIMES[1]),
            (3, 2, FIXTURE_TIMES[2]),
            (4, 3, FIXTURE_TIMES[3]),
        ]
    );
    assert_eq!((tree.current, tree.redo, tree.last), (2, Some(3), 4));
    let (back, forward) = walk(&mut buffer);
    assert_eq!(back, FIXTURE_BACK);
    assert_eq!(forward, FIXTURE_FORWARD);
    assert!(
        !store.tree_file_of(path).unwrap().exists(),
        "reading writes no .undotree"
    );
}

#[cfg(unix)]
#[test]
fn v1_record_is_unchanged() {
    let path = Path::new(FIXTURE_PATH);
    // A linear history writes the bytes the base build wrote, and no tree.
    let record = fixture_buffer().export_undo().unwrap();
    assert_eq!(record.tree, None);
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    store.write(path, &record).unwrap();
    assert_eq!(
        fs::read(store.file_of(path).unwrap()).unwrap(),
        fixture_bytes()
    );
    assert!(!store.tree_file_of(path).unwrap().exists());

    // A branched one writes its current branch's, as a twin holding only
    // that branch would, and the tree beside it.
    let (branched, twin) = branched_and_twin();
    let record = branched.export_undo().unwrap();
    assert_eq!(record_shape(&record), [(1, 0), (2, 1), (3, 1), (4, 3)]);
    let twin_record = twin.export_undo().unwrap();
    assert_eq!(twin_record.tree, None);
    assert_eq!(record.entries, twin_record.entries);
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    store.write(path, &record).unwrap();
    let bytes = fs::read(store.file_of(path).unwrap()).unwrap();
    assert_eq!(bytes, undo_bytes(&twin_record, path));
    assert!(store.tree_file_of(path).unwrap().exists());
    assert_eq!(&bytes[..8], b"feundo\0\n");
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    // Alone, as an old build finds it: it reads whole (the v1 decoder
    // refuses trailing bytes), as the twin's record.
    let alone = tempfile::tempdir().unwrap();
    let old = store_in(alone.path());
    write_v1(&old, path, &bytes);
    assert_eq!(old.read(path).unwrap(), Some(twin_record));
}

/// A walk away and back, which marks the tree as maybe branched, still
/// leaves one branch: the `.undo` holds it, and no tree is written.
#[test]
fn one_branch_after_a_walk_writes_no_tree() {
    let (mut buffer, now) = clocked("");
    append(&mut buffer, &now, 1_000, "a");
    append(&mut buffer, &now, 2_000, "b");
    append(&mut buffer, &now, 3_000, "c");
    buffer.undo_to(&Origin::User, 1).unwrap().unwrap();
    buffer.undo_to(&Origin::User, 2).unwrap().unwrap();
    let record = buffer.export_undo().unwrap();
    assert_eq!(record.tree, None);
    let mut imported = reopened(record, &text(&buffer));
    assert_eq!(walk(&mut imported), walk(&mut buffer));
}

/// After a downgrade, an old build writes a `.undo` of its own; on the
/// upgrade that record is what reads, and the stale tree goes on the next
/// write.
#[test]
fn an_older_builds_later_record_wins() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let path = dir.path().join("a.txt");
    let (branched, _) = branched_and_twin();
    let record = branched.export_undo().unwrap();
    store.write(&path, &record).unwrap();
    assert_eq!(store.read(&path).unwrap().as_ref(), Some(&record));
    let tree_file = store.tree_file_of(&path).unwrap();
    let stale = fs::read(&tree_file).unwrap();

    // The old build imported the `.undo` as one branch, the user typed on,
    // and it wrote that.
    let mut old = reopened(
        UndoRecord {
            tree: None,
            ..record.clone()
        },
        &text(&branched),
    );
    let end = old.len();
    old.edit([(end..end, "quatre ")], Origin::User);
    // An old build writes only the entries.
    let later = UndoRecord {
        tree: None,
        ..old.export_undo().unwrap()
    };
    write_v1(&store, &path, &undo_bytes(&later, &path));

    let read = store.read(&path).unwrap().expect("the later record");
    assert_eq!(read, later, "the stale tree is ignored");
    assert_eq!(fs::read(&tree_file).unwrap(), stale, "and left");
    let mut upgraded = reopened(read, &text(&old));
    let tree = upgraded.undo_tree(&Origin::User);
    assert!(
        tree.nodes.iter().all(|node| node.parent + 1 == node.seq),
        "one branch: {:?}",
        shape(&tree)
    );
    // The current line is all there.
    let mut old_walk = old;
    assert_eq!(walk(&mut upgraded), walk(&mut old_walk));

    // The next write replaces the stale tree: with a branch to keep...
    upgraded.undo(user).unwrap();
    let end = upgraded.len();
    upgraded.edit([(end..end, "cinq ")], Origin::User);
    let newest = upgraded.export_undo().unwrap();
    assert!(newest.tree.is_some());
    store.write(&path, &newest).unwrap();
    assert_ne!(fs::read(&tree_file).unwrap(), stale);
    assert_eq!(store.read(&path).unwrap(), Some(newest));
    // ...and without, by removing it.
    write_v1(&store, &path, &undo_bytes(&later, &path));
    store.write(&path, &later).unwrap();
    assert!(!tree_file.exists());
    assert_eq!(store.read(&path).unwrap(), Some(later));
}

#[test]
fn orphan_and_unknown_trees() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let path = dir.path().join("a.txt");
    let (branched, _) = branched_and_twin();
    let record = branched.export_undo().unwrap();
    let file = store.file_of(&path).unwrap();
    let tree_file = store.tree_file_of(&path).unwrap();

    // A tree without its `.undo` is no record, and is pruned.
    store.write(&path, &record).unwrap();
    fs::remove_file(&file).unwrap();
    assert_eq!(store.read(&path).unwrap(), None);
    assert!(tree_file.exists(), "reading leaves it");
    assert_eq!(store.prune(SystemTime::now()).unwrap(), 0, "no record went");
    assert!(!tree_file.exists(), "pruned");

    // A tree of a version this build doesn't know is ignored and left.
    store.write(&path, &record).unwrap();
    let mut bytes = fs::read(&tree_file).unwrap();
    bytes[8] = bytes[8].wrapping_add(1);
    fs::write(&tree_file, &bytes).unwrap();
    let read = store.read(&path).unwrap().expect("the .undo reads");
    assert_eq!((read.entries, read.tree), (record.entries.clone(), None));
    assert_eq!(fs::read(&tree_file).unwrap(), bytes, "left alone");
    assert_eq!(store.prune(SystemTime::now()).unwrap(), 0);
    assert!(tree_file.exists(), "its .undo is there");

    // A corrupt one is ignored and removed.
    store.write(&path, &record).unwrap();
    let mut bytes = fs::read(&tree_file).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x55;
    fs::write(&tree_file, &bytes).unwrap();
    let read = store.read(&path).unwrap().expect("the .undo reads");
    assert_eq!(read.tree, None);
    assert!(!tree_file.exists(), "a corrupt tree is removed");

    // ...under the lock, only while it's the bytes that didn't read: a
    // tree written meanwhile stays.
    store.write(&path, &record).unwrap();
    for _ in 0..200 {
        fs::write(&tree_file, b"corrupt").unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| store.read(&path).unwrap());
            scope.spawn(|| store.write(&path, &record).unwrap());
        });
        assert_eq!(store.read(&path).unwrap().as_ref(), Some(&record));
    }

    // Another file's tree under the same key isn't this one's, and stays
    // through this file's remove; this file's own goes with its `.undo`.
    let other = dir.path().join("b.txt");
    store.write(&path, &record).unwrap();
    fs::rename(&tree_file, store.tree_file_of(&other).unwrap()).unwrap();
    fs::rename(&file, store.file_of(&other).unwrap()).unwrap();
    store.write(&other, &record).unwrap();
    assert_eq!(store.read(&other).unwrap().unwrap().tree, record.tree);
    fs::rename(store.tree_file_of(&other).unwrap(), &tree_file).unwrap();
    store.write(&path, &record).unwrap();
    store.remove(&path).unwrap();
    assert!(!file.exists() && !tree_file.exists());
    assert!(store.file_of(&other).unwrap().exists());
}

#[test]
fn branches_survive_a_round_trip() {
    let (mut buffer, now) = clocked("");
    append(&mut buffer, &now, 1_000, "a"); // 1
    append(&mut buffer, &now, 2_000, "b"); // 2, from 1
    buffer.undo(user).unwrap();
    append(&mut buffer, &now, 3_000, "c"); // 3, from 1
    append(&mut buffer, &now, 4_000, "d"); // 4, from 3
    buffer.undo(user).unwrap();
    buffer.undo(user).unwrap();
    // 5, from 1: two batches, one of them in two places.
    now.store(5_000, Ordering::Relaxed);
    buffer.start_transaction(Origin::User);
    buffer.edit([(0..0, "<"), (1..1, ">")], Origin::User);
    buffer.edit([(3..3, "é")], Origin::User);
    buffer.end_transaction();
    buffer.undo_to(&Origin::User, 3).unwrap().unwrap();
    append(&mut buffer, &now, 6_000, "g"); // 6, from 3
    buffer.undo_to(&Origin::User, 5).unwrap().unwrap();
    append(&mut buffer, &now, 7_000, "h"); // 7, from 5
    buffer.undo(user).unwrap();
    let tree = buffer.undo_tree(&Origin::User);
    assert_eq!(
        (tree.nodes.iter())
            .map(|node| (node.seq, node.parent))
            .collect::<Vec<_>>(),
        [(1, 0), (2, 1), (3, 1), (4, 3), (5, 1), (6, 3), (7, 5)]
    );
    assert_eq!((tree.current, tree.redo), (5, Some(7)));

    let record = round_trip(&mut buffer);
    // In the history's order, each with its own parent.
    assert_eq!(
        record_shape(&record),
        [(1, 0), (2, 1), (3, 1), (4, 3), (5, 1), (6, 3), (7, 5)]
    );
    let tree = record.tree.as_ref().unwrap();
    let undone: Vec<(u64, u64, bool)> = (tree.nodes.iter())
        .map(|node| (node.seq, node.undone, node.chosen))
        .collect();
    // Undone in turn: 2; 4; 3, redone for 6; 6, then 3 again (to 5); 7.
    // Redo from 3 takes 6 again, from 5 takes 7.
    assert_eq!(
        undone,
        [
            (1, 0, false),
            (2, 1, false),
            (3, 4, false),
            (4, 2, false),
            (5, 0, false),
            (6, 3, true),
            (7, 5, true)
        ]
    );
}

#[test]
fn tree_record_is_capped() {
    // Three abandoned branches of two nodes each from the root, then a
    // current branch leaving room for three nodes.
    let (mut buffer, now) = clocked("");
    let mut time = 0;
    for pair in ["ab", "cd", "ef"] {
        for c in pair.chars() {
            time += 1;
            append(&mut buffer, &now, time, &c.to_string());
        }
        buffer.undo(user).unwrap();
        buffer.undo(user).unwrap();
    }
    for _ in 0..MAX_ENTRIES - 3 {
        time += 1;
        append(&mut buffer, &now, time, "x");
    }
    let record = buffer.export_undo().unwrap();
    assert_eq!(record.entries.len(), MAX_ENTRIES - 3, "the .undo's first");
    let tree = record.tree.as_ref().unwrap();
    // The applied nodes first, then the others newest made first, each with
    // its parent: 6 with 5, then 4 would need 3 as well, which doesn't fit,
    // so 3 alone.
    let branches: Vec<(u64, u64)> = (tree.nodes.iter())
        .filter(|node| node.undone > 0)
        .map(|node| (node.seq, node.parent))
        .collect();
    assert_eq!(branches, [(3, 0), (5, 0), (6, 5)]);
    assert_eq!(tree.nodes.len(), MAX_ENTRIES);
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let path = dir.path().join("a.txt");
    store.write(&path, &record).unwrap();
    let read = store.read(&path).unwrap().unwrap();
    assert_eq!(read, record);
    let imported = reopened(read, &text(&buffer));
    let shape = imported.undo_tree(&Origin::User);
    assert_eq!(shape.nodes.len(), MAX_ENTRIES);
    assert!(
        (shape.nodes.iter()).all(|node| shape.contains(node.parent)),
        "no node without its parent"
    );

    // Bytes: two MiB on the current branch leave room for one more.
    let mib = 1 << 20;
    let (mut buffer, now) = clocked("");
    for (n, digit) in ["1", "2", "3"].into_iter().enumerate() {
        append(&mut buffer, &now, n as u64, &digit.repeat(mib));
        buffer.undo(user).unwrap();
    }
    append(&mut buffer, &now, 10, &"a".repeat(mib));
    append(&mut buffer, &now, 11, &"b".repeat(mib));
    let record = buffer.export_undo().unwrap();
    let tree = record.tree.as_ref().unwrap();
    assert_eq!(
        (tree.nodes.iter())
            .filter(|node| node.undone > 0)
            .map(|node| (node.seq, node.parent))
            .collect::<Vec<_>>(),
        [(3, 0)],
        "the newest"
    );
    assert!(tree.bytes() <= MAX_BYTES, "{}", tree.bytes());
}

/// The `.undo` holds the user's run since another origin's change; the
/// tree stands apart from it, so a branch from before that run is kept.
#[test]
fn a_branch_from_before_the_entries_is_kept() {
    let (mut buffer, now) = clocked("");
    append(&mut buffer, &now, 1_000, "a"); // 1, from the root
    buffer.undo(user).unwrap();
    append(&mut buffer, &now, 2_000, "b"); // 2, from the root
    buffer.edit([(1..1, "!")], ai()).unwrap();
    append(&mut buffer, &now, 3_000, "c"); // 3, from 2
    buffer.undo(user).unwrap();
    append(&mut buffer, &now, 4_000, "d"); // 4, from 2
    let entries = buffer.export_undo().unwrap().entries;
    assert_eq!(entries.len(), 1, "the AI's change ends the user's run");
    let record = round_trip(&mut buffer);
    assert_eq!(record_shape(&record), [(1, 0), (2, 0), (3, 2), (4, 2)]);
}

/// When the caps leave applied nodes out, the oldest, the record's root is
/// the state they leave: a branch from it is kept, hanging from the root,
/// and one from further back, whose state the record can't have, isn't.
#[test]
fn a_branch_from_before_the_records_root_is_left_out() {
    let mib = 1 << 20;
    let (mut buffer, now) = clocked("");
    append(&mut buffer, &now, 1_000, "p"); // 1, from the root
    buffer.undo(user).unwrap();
    append(&mut buffer, &now, 2_000, &"x".repeat(3 * mib)); // 2, from the root
    append(&mut buffer, &now, 3_000, "c"); // 3, from 2
    buffer.undo(user).unwrap();
    append(&mut buffer, &now, 4_000, &"y".repeat(mib)); // 4, from 2
    let record = buffer.export_undo().unwrap();
    // 4 fits, 2 doesn't: 2's state is the record's root.
    assert_eq!(record_shape(&record), [(3, 0), (4, 0)]);
    let imported = reopened(record, &text(&buffer));
    for seq in [3, 4] {
        assert_eq!(
            text_at(&imported, seq),
            text_at(&buffer, seq),
            "state {seq}"
        );
    }
    assert_eq!(text_at(&imported, 0), text_at(&buffer, 2));
}

/// The `.undotree` goes in before the `.undo`, so a crash between leaves
/// a tree that doesn't match, which reads as the `.undo` alone, as does a
/// torn one.
#[test]
fn tree_written_first_and_torn_trees_fall_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let path = dir.path().join("a.txt");
    let (branched, twin) = branched_and_twin();
    let record = branched.export_undo().unwrap();
    let file = store.file_of(&path).unwrap();
    let tree_file = store.tree_file_of(&path).unwrap();

    // The `.undo`'s rename fails (a directory is in its way): the tree is
    // in already.
    fs::create_dir_all(&file).unwrap();
    assert!(store.write(&path, &record).is_err());
    assert!(tree_file.exists(), "the tree is renamed in first");
    fs::remove_dir(&file).unwrap();
    assert_eq!(store.read(&path).unwrap(), None, "no .undo, no record");
    let temps: Vec<PathBuf> = (fs::read_dir(store.dir()).unwrap())
        .map(|item| item.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "tmp"))
        .collect();
    assert_eq!(temps, Vec::<PathBuf>::new(), "no temporary left");

    // A crash between the renames: the tree is the next record's, the
    // `.undo` the last's.
    let mut earlier = Buffer::new(&text(&twin));
    earlier.edit([(0..0, "zero ")], Origin::User);
    earlier.undo(user).unwrap();
    let last = earlier.export_undo().unwrap();
    store.write(&path, &last).unwrap();
    let last_undo = fs::read(&file).unwrap();
    store.write(&path, &record).unwrap();
    fs::write(&file, &last_undo).unwrap();
    assert_eq!(store.read(&path).unwrap(), Some(last.clone()));
    assert!(
        tree_file.exists(),
        "a mismatched tree is left for the next write"
    );

    // A torn tree: the `.undo` alone, and the tree goes.
    store.write(&path, &record).unwrap();
    let bytes = fs::read(&tree_file).unwrap();
    fs::write(&tree_file, &bytes[..bytes.len() - 3]).unwrap();
    let read = store.read(&path).unwrap().unwrap();
    assert_eq!((read.entries, read.tree), (record.entries, None));
    assert!(!tree_file.exists());
}

/// Importing the user's history leaves the saves another origin has on
/// its root (T851 review F5).
#[test]
fn another_origin_keeps_its_root_saves() {
    let mut buffer = Buffer::new("x");
    buffer.edit([(1..1, "y")], ai()).unwrap();
    buffer.compact_log(buffer.version());
    buffer.did_save();
    buffer.edit([(2..2, "z")], Origin::User).unwrap();
    buffer.compact_log(buffer.version());
    buffer.did_save();
    assert_eq!(buffer.undo_tree(&ai()).root_saves, [1, 2]);

    let mut original = Buffer::new("xy");
    original.edit([(2..2, "z")], Origin::User).unwrap();
    buffer.import_undo(original.export_undo().unwrap()).unwrap();
    assert_eq!(
        buffer.undo_tree(&ai()).root_saves,
        [1, 2],
        "both saves stay"
    );
    buffer.undo(user).unwrap();
    assert_eq!(text(&buffer), "xy");
}

/// A save made at the text a record ends at is on the imported node, and
/// history_writes says so (T851 review F6).
#[test]
fn imported_saves_match_history_writes() {
    let mut buffer = Buffer::new("a");
    buffer.did_save();
    let mut original = Buffer::new("");
    original.edit([(0..0, "a")], Origin::User).unwrap();
    buffer.import_undo(original.export_undo().unwrap()).unwrap();

    let tree = buffer.undo_tree(&Origin::User);
    assert_eq!(tree.nodes.len(), 1);
    let node = &tree.nodes[0];
    assert_eq!(node.saves, [1]);
    let at_node = [HistoryWrite {
        number: 1,
        transaction: Some(node.transaction),
    }];
    assert_eq!(buffer.history_writes(user), at_node);
    // Undone, redo still reaches it.
    buffer.undo(user).unwrap();
    assert_eq!(buffer.history_writes(user), at_node);
    // Abandoned, it doesn't.
    buffer.edit([(0..0, "b")], Origin::User).unwrap();
    assert_eq!(buffer.history_writes(user), []);
    assert_eq!(buffer.undo_tree(&Origin::User).nodes[0].saves, [1]);
}

/// A tree with a late node (a transaction set aside, then first changed
/// after a newer one, `UndoNode::with`'s case) comes back as it was: each
/// node's parent and state, not the order the entries walk (review F5).
#[test]
fn a_late_tree_keeps_its_shape() {
    // Abandoned: 1 from the root. Current: n (2) and t (3, late, made
    // from n's state), t first in the history, so undo takes n first.
    let (mut buffer, now) = clocked("...");
    append(&mut buffer, &now, 1_000, "a");
    buffer.undo(user).unwrap();
    now.store(2_000, Ordering::Relaxed);
    buffer.start_transaction(Origin::User);
    buffer.with_transaction_aside(|buffer| buffer.edit([(3..3, "n")], Origin::User));
    now.store(3_000, Ordering::Relaxed);
    buffer.edit([(0..0, "t")], Origin::User).unwrap();
    buffer.end_transaction();
    assert_eq!(text(&buffer), "t...n");
    assert_eq!(text_at(&buffer, 3), "t...n");
    let record = round_trip(&mut buffer);
    assert_eq!(record_shape(&record), [(1, 0), (3, 2), (2, 0)]);

    // Undo takes n back from under t: the text is no state's.
    let late = || {
        let (mut buffer, now) = clocked("...");
        now.store(1_000, Ordering::Relaxed);
        buffer.start_transaction(Origin::User);
        buffer.with_transaction_aside(|buffer| buffer.edit([(3..3, "n")], Origin::User));
        now.store(2_000, Ordering::Relaxed);
        buffer.edit([(0..0, "t")], Origin::User).unwrap();
        buffer.end_transaction();
        buffer.undo(user).unwrap();
        assert_eq!(text(&buffer), "t...");
        (buffer, now)
    };
    let (mut buffer, _) = late();
    assert_eq!(
        buffer.undo_tree(&Origin::User).current,
        0,
        "no state's text"
    );
    round_trip(&mut buffer);
    // A change then is made with t applied off its path.
    let (mut buffer, now) = late();
    append(&mut buffer, &now, 3_000, "x");
    let tree = buffer.undo_tree(&Origin::User);
    let x = tree.node(3).unwrap();
    assert_eq!((x.parent, x.with.as_slice()), (0, &[2][..]));
    let record = round_trip(&mut buffer);
    let with: Vec<(u64, Vec<u64>)> = (record.tree.as_ref().unwrap().nodes.iter())
        .map(|node| (node.seq, node.with.clone()))
        .collect();
    assert_eq!(with, [(2, vec![]), (1, vec![]), (3, vec![2])]);
}

/// A line-ending step is a node like any other: on an abandoned branch
/// and on the current one, numbered, with its parent, and undo and redo
/// set the line ending back and forth after a reopen (review F1).
#[test]
fn line_ending_steps_are_kept() {
    let (mut buffer, now) = clocked("");
    append(&mut buffer, &now, 1_000, "a"); // 1
    now.store(2_000, Ordering::Relaxed);
    buffer.change_line_ending(LineEnding::CrLf, Origin::User); // 2, from 1
    append(&mut buffer, &now, 3_000, "b"); // 3, from 2
    buffer.undo(user).unwrap();
    buffer.undo(user).unwrap();
    append(&mut buffer, &now, 4_000, "c"); // 4, from 1
    now.store(5_000, Ordering::Relaxed);
    buffer.change_line_ending(LineEnding::CrLf, Origin::User); // 5, from 4
    let record = round_trip(&mut buffer);
    assert_eq!(
        record_shape(&record),
        [(1, 0), (2, 1), (3, 2), (4, 1), (5, 4)]
    );
    let tree = record.tree.as_ref().unwrap();
    assert_eq!(
        (tree.nodes[1].batches.len(), tree.nodes[1].line_ending),
        (0, Some((LineEnding::Lf, LineEnding::CrLf)))
    );

    // Reopened, a walk to the abandoned branch sets its line ending.
    let mut imported = Buffer::new(&text(&buffer));
    imported.set_line_ending(LineEnding::CrLf);
    imported.import_undo(record).unwrap();
    imported.undo_to(&Origin::User, 3).unwrap().unwrap();
    assert_eq!(
        (text(&imported), imported.line_ending()),
        ("ab".into(), LineEnding::CrLf)
    );
    imported.undo(user).unwrap();
    assert_eq!(
        (text(&imported), imported.line_ending()),
        ("a".into(), LineEnding::CrLf)
    );
    imported.undo(user).unwrap();
    assert_eq!(
        (text(&imported), imported.line_ending()),
        ("a".into(), LineEnding::Lf)
    );
    imported.redo(user).unwrap();
    assert_eq!(
        imported.line_ending(),
        LineEnding::CrLf,
        "redo takes 2 again"
    );
}

/// A restored backup's step, undone and branched from, is kept like any
/// other change (review F1).
#[test]
fn a_restored_backups_branch_is_kept() {
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("f.txt");
    fs::write(&path, "one\n").unwrap();
    let mut edited = Buffer::from_file(fs::File::open(&path).unwrap()).unwrap();
    edited.edit([(3..3, " two")], Origin::User).unwrap();
    let backups = fe_buffer::BackupStore::new(files.path().join("backups"));
    let id = fe_buffer::BackupId::new();
    let meta = fe_buffer::BackupMeta::for_buffer(&edited, Some(path.clone()), "f.txt");
    backups.write(id, &meta, edited.text()).unwrap();
    let backup = backups.read(id).unwrap();

    let mut buffer = Buffer::from_backup(Some(fs::File::open(&path).unwrap()), &backup).unwrap();
    assert_eq!(text(&buffer), "one two\n");
    buffer.undo(user).unwrap();
    buffer.edit([(3..3, "!")], Origin::User).unwrap();
    let record = round_trip(&mut buffer);
    assert_eq!(record_shape(&record), [(1, 0), (2, 0)]);
}

/// A backup restored in another line ending than the file's: the restore
/// is kept with its switch of line ending, so a line-ending step after it
/// rebuilds, and undo and redo set the line ending as they did (rev 4 F7).
#[test]
fn a_restore_in_another_line_ending_is_kept() {
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("f.txt");
    fs::write(&path, "one\n").unwrap();
    let mut edited = Buffer::from_file(fs::File::open(&path).unwrap()).unwrap();
    edited.edit([(3..3, " two")], Origin::User).unwrap();
    edited.set_line_ending(LineEnding::CrLf);
    let backups = fe_buffer::BackupStore::new(files.path().join("backups"));
    let id = fe_buffer::BackupId::new();
    let meta = fe_buffer::BackupMeta::for_buffer(&edited, Some(path.clone()), "f.txt");
    backups.write(id, &meta, edited.text()).unwrap();
    let backup = backups.read(id).unwrap();

    let mut buffer = Buffer::from_backup(Some(fs::File::open(&path).unwrap()), &backup).unwrap();
    assert_eq!(
        (text(&buffer), buffer.line_ending()),
        ("one two\n".into(), LineEnding::CrLf)
    );
    buffer.undo(user).unwrap();
    assert_eq!(buffer.line_ending(), LineEnding::Lf, "the file's");
    // A branch from the file's text, then a line-ending step on it.
    buffer.edit([(3..3, "!")], Origin::User).unwrap(); // 2, from the root
    buffer.change_line_ending(LineEnding::CrLf, Origin::User); // 3, from 2
    let record = round_trip(&mut buffer);
    assert_eq!(record_shape(&record), [(1, 0), (2, 0), (3, 2)]);
    let restore = &record.tree.as_ref().unwrap().nodes[0];
    assert_eq!(
        restore.line_ending,
        Some((LineEnding::Lf, LineEnding::CrLf))
    );
    assert!(!restore.batches.is_empty());

    // Reopened, a walk back to the restore sets the backup's line ending.
    let mut imported = Buffer::new(&text(&buffer));
    imported.set_line_ending(buffer.line_ending());
    imported.import_undo(record).unwrap();
    imported.undo_to(&Origin::User, 1).unwrap().unwrap();
    assert_eq!(
        (text(&imported), imported.line_ending()),
        ("one two\n".into(), LineEnding::CrLf)
    );
    imported.undo(user).unwrap();
    assert_eq!(
        (text(&imported), imported.line_ending()),
        ("one\n".into(), LineEnding::Lf)
    );
}

/// A history whose current branch changes no text, only the line ending,
/// keeps its tree: the `.undo` has no entries, the tree the line-ending
/// step and the abandoned insert (rev 4 F1).
#[test]
fn a_line_ending_only_history_is_kept() {
    let (mut buffer, now) = clocked("x");
    append(&mut buffer, &now, 1_000, "a"); // 1
    buffer.undo(user).unwrap();
    now.store(2_000, Ordering::Relaxed);
    buffer.change_line_ending(LineEnding::CrLf, Origin::User); // 2, from the root
    let record = round_trip(&mut buffer);
    assert_eq!(record.entries, [], "no text change on the current branch");
    assert_eq!(record_shape(&record), [(1, 0), (2, 0)]);

    // Reopened, undo takes the line ending back, and the insert is there.
    let mut imported = Buffer::new("x");
    imported.set_line_ending(LineEnding::CrLf);
    imported.import_undo(record).unwrap();
    imported.undo(user).unwrap();
    assert_eq!(imported.line_ending(), LineEnding::Lf);
    imported.undo_to(&Origin::User, 1).unwrap().unwrap();
    assert_eq!(text(&imported), "xa");
}

/// The `.undo` is the base build's whatever line-ending steps there are,
/// and the tree keeps its entries first: under more steps than the room
/// left, the oldest steps go, what follows hanging from what they hung
/// from, so the edit is still undone after a reopen (rev 4 F6).
#[test]
fn undo_entries_come_first_among_line_ending_steps() {
    let path = Path::new("/fixture/steps.txt");
    for steps in [MAX_ENTRIES - 1, MAX_ENTRIES, MAX_ENTRIES + 5] {
        let (mut buffer, now) = clocked("");
        append(&mut buffer, &now, 1, "edit"); // 1
        for n in 0..steps {
            let line_ending = if n % 2 == 0 {
                LineEnding::CrLf
            } else {
                LineEnding::Lf
            };
            buffer.change_line_ending(line_ending, Origin::User);
        }
        let (mut twin, now) = clocked("");
        append(&mut twin, &now, 1, "edit");
        let twin_record = twin.export_undo().unwrap();

        let record = buffer.export_undo().unwrap();
        assert_eq!(record.entries, twin_record.entries, "{steps} steps");
        assert_eq!(
            undo_bytes(&record, path),
            undo_bytes(&twin_record, path),
            "the base build's .undo"
        );
        let tree = record.tree.as_ref().unwrap();
        assert!(tree.nodes.len() <= MAX_ENTRIES, "{}", tree.nodes.len());
        assert!(tree.nodes.iter().any(|node| node.seq == 1), "the edit");
        let newest = steps as u64 + 1;
        assert!(
            tree.nodes.iter().any(|node| node.seq == newest),
            "the newest step"
        );

        let mut imported = Buffer::new(&text(&buffer));
        imported.set_line_ending(buffer.line_ending());
        imported.import_undo(record).unwrap();
        let tree = imported.undo_tree(&Origin::User);
        // Every step that fits; over the room, the oldest kept one can go
        // as well, when hanging from the edit leaves it nothing to change.
        let nodes = tree.nodes.len();
        if steps < MAX_ENTRIES {
            assert_eq!(nodes, steps + 1, "all are kept");
        } else {
            assert!((MAX_ENTRIES - 1..=MAX_ENTRIES).contains(&nodes), "{nodes}");
        }
        assert!(tree.node(1).is_some(), "the edit is a node after a reopen");
        imported.undo_to(&Origin::User, 0).unwrap().unwrap();
        assert_eq!(
            (text(&imported), imported.line_ending()),
            ("".into(), LineEnding::Lf)
        );
        imported.undo_to(&Origin::User, newest).unwrap().unwrap();
        assert_eq!(
            (text(&imported), imported.line_ending()),
            ("edit".into(), buffer.line_ending())
        );
    }
}

/// The branch redo takes from a state off the current branch is kept, also
/// when it isn't that state's newest child (review F2).
#[test]
fn a_chosen_branch_off_the_current_branch_is_kept() {
    let (mut buffer, now) = clocked("");
    append(&mut buffer, &now, 1_000, "a"); // 1
    append(&mut buffer, &now, 2_000, "b"); // 2, from 1
    buffer.undo(user).unwrap();
    append(&mut buffer, &now, 3_000, "c"); // 3, from 1
    buffer.undo(user).unwrap();
    // Redo from 1 takes the older child, 2.
    buffer.set_redo_branch(&Origin::User, 2).unwrap();
    buffer.undo(user).unwrap();
    append(&mut buffer, &now, 4_000, "d"); // 4, from the root
    let record = buffer.export_undo().unwrap();
    let chosen: Vec<(u64, bool)> = (record.tree.as_ref().unwrap().nodes.iter())
        .map(|node| (node.seq, node.chosen))
        .collect();
    // 1, abandoned from the root, isn't redo's there: 4 was made since.
    assert_eq!(chosen, [(1, false), (2, true), (3, false), (4, false)]);
    let mut imported = reopened(record, &text(&buffer));
    for reopened in [&mut buffer, &mut imported] {
        reopened.undo_to(&Origin::User, 1).unwrap().unwrap();
        reopened.redo(user).unwrap().unwrap();
        assert_eq!(text(reopened), "ab", "redo from 1 takes 2");
    }
    round_trip(&mut buffer);
}

/// A tree is pruned with its `.undo`, never on its own age: an old build
/// can rewrite the `.undo` to the same bytes, which the tree still matches
/// (review F3).
#[test]
fn prune_ages_a_tree_with_its_undo() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let path = dir.path().join("a.txt");
    let (branched, _) = branched_and_twin();
    let record = branched.export_undo().unwrap();
    store.write(&path, &record).unwrap();
    let tree_file = store.tree_file_of(&path).unwrap();
    let now = SystemTime::now();
    let old = now - std::time::Duration::from_secs(40 * 24 * 60 * 60);
    fs::File::options()
        .write(true)
        .open(&tree_file)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(store.prune(now).unwrap(), 0);
    assert!(tree_file.exists(), "its .undo is fresh");
    assert_eq!(store.read(&path).unwrap(), Some(record));

    // With its `.undo` too old, both go.
    fs::File::options()
        .write(true)
        .open(store.file_of(&path).unwrap())
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(store.prune(now).unwrap(), 1);
    assert!(!tree_file.exists());
}

/// A tree that reads and is linked, but whose branch doesn't apply to its
/// parent's text, is left out: the `.undo`'s entries still import, as one
/// branch (review F4).
#[test]
fn a_tree_whose_branch_does_not_apply_imports_its_entries() {
    let (branched, twin) = branched_and_twin();
    let mut record = branched.export_undo().unwrap();
    let tree: &mut UndoTreeRecord = record.tree.as_mut().unwrap();
    tree.nodes[1].batches[0].edits[0].range = 400..400;
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let path = dir.path().join("a.txt");
    store.write(&path, &record).unwrap();
    let read = store.read(&path).unwrap().unwrap();
    assert!(read.tree.is_some(), "the store can't tell");
    let mut imported = reopened(read, &text(&branched));
    let tree = imported.undo_tree(&Origin::User);
    assert_eq!(
        (tree.nodes.iter())
            .map(|node| (node.seq, node.parent))
            .collect::<Vec<_>>(),
        [(1, 0), (2, 1), (3, 2)],
        "the entries, one branch"
    );
    let mut twin = twin;
    assert_eq!(walk(&mut imported), walk(&mut twin));
}
