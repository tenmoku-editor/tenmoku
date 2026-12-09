//! A file's timeline: its commits, local history entries and undo states
//! merged into one list in time order, labelled, and read back as text.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use fe_buffer::{
    Buffer, LocalHistory, Origin, TransactionId, UndoNode, UndoTree,
    local_history::{Entry, EntryId, Reason},
};
use fe_git::{CommitInfo, FileCommit};
use gpui::TestAppContext;

use super::file_timeline::{Point, Source, TextOf, UNDO_LIMIT, day, label, merge};
use super::local_history_view::stamp;
use crate::tests::find_bar::{editor, opened, pane};

/// A time to build points around, in milliseconds since the Unix epoch.
const T: u64 = 1_765_000_000_000;

fn time(at_unix_ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(at_unix_ms)
}

/// A commit of `path`, made at `at_unix_ms` (to the second).
fn commit(short: &str, at_unix_ms: u64) -> FileCommit {
    FileCommit {
        commit: Arc::new(CommitInfo {
            id: format!("{short}{}", "0".repeat(33)),
            short: short.to_owned(),
            author: String::from("Ada"),
            email: String::from("ada@example.com"),
            time: (at_unix_ms / 1000) as i64,
            offset_minutes: 0,
            summary: format!("Commit {short}"),
            message: format!("Commit {short}\n"),
        }),
        path: PathBuf::from("/project/a.txt"),
        from: None,
    }
}

/// An id an entry can have: `EntryId` is only ever a store's.
fn entry_id() -> EntryId {
    let dir = tempfile::tempdir().unwrap();
    let store = LocalHistory::new(dir.path().join("history"));
    let id = store.record(
        &dir.path().join("a.txt"),
        b"text",
        Reason::Saved,
        SystemTime::now(),
    );
    id.unwrap().expect("the entry is recorded")
}

fn entry(id: EntryId, at_unix_ms: u64, reason: Reason) -> Entry {
    Entry {
        id,
        time: time(at_unix_ms),
        reason,
        len: 10,
    }
}

/// A transaction id a node can have: only a buffer makes them.
fn transaction() -> TransactionId {
    Buffer::new("").edit([(0..0, "a")], Origin::User).unwrap()
}

/// A tree of `nodes`, `(seq, at_unix_ms, saved)`, each the child of the one
/// before, `current` its current state.
fn tree(nodes: &[(u64, u64, bool)], current: u64) -> UndoTree {
    let transaction = transaction();
    UndoTree {
        nodes: (nodes.iter())
            .map(|&(seq, at_unix_ms, saved)| UndoNode {
                seq,
                parent: seq - 1,
                transaction,
                at_unix_ms,
                inserted: 1,
                removed: 0,
                saves: if saved { vec![seq] } else { Vec::new() },
                with: Vec::new(),
            })
            .collect(),
        current,
        last: nodes.last().map_or(0, |node| node.0),
        ..UndoTree::default()
    }
}

/// What each point is: `c <short>`, `h <ms>` for an entry, `u <seq>`, the
/// sources joined with `+`, and when.
fn shape(points: &[Point]) -> Vec<(String, u64)> {
    (points.iter())
        .map(|point| {
            let sources: Vec<String> = (point.sources.iter())
                .map(|source| match source {
                    Source::Commit { commit, .. } => format!("c {}", commit.short),
                    Source::History { reason, .. } => format!("h {reason:?}"),
                    Source::Undo { seq, .. } => format!("u {seq}"),
                })
                .collect();
            (sources.join("+"), point.at_unix_ms - T)
        })
        .collect()
}

fn owned(shape: &[(&str, u64)]) -> Vec<(String, u64)> {
    (shape.iter())
        .map(|&(what, at)| (what.to_owned(), at))
        .collect()
}

#[test]
fn points_are_ordered_by_time_oldest_first() {
    let id = entry_id();
    // Newest first, as `file_log` lists them.
    let commits = vec![commit("bbbbbbb", T + 5000), commit("aaaaaaa", T + 1000)];
    let entries = vec![
        entry(id, T + 3000, Reason::Saved),
        entry(id, T + 1000, Reason::External),
    ];
    // Node 4 is the current state: Now, not a point.
    let tree = tree(
        &[
            (1, T + 1000, false),
            (2, T + 2000, false),
            (3, T + 4000, false),
            (4, T + 6000, false),
        ],
        4,
    );

    let timeline = merge(commits, entries, &tree);

    assert_eq!(
        shape(&timeline.points),
        owned(&[
            ("c aaaaaaa", 1000),
            ("h External", 1000),
            ("u 1", 1000),
            ("u 2", 2000),
            ("h Saved", 3000),
            ("u 3", 4000),
            ("c bbbbbbb", 5000),
        ])
    );
}

#[test]
fn save_in_both_sources_is_one_point() {
    let id = entry_id();
    let saved = tree(&[(1, T, true), (2, T + 60_000, false)], 2);

    // 800 ms after the state saved at: the one save.
    let near = merge(Vec::new(), vec![entry(id, T + 800, Reason::Saved)], &saved);
    assert_eq!(shape(&near.points), owned(&[("h Saved+u 1", 800)]));
    assert!(matches!(
        near.points[0].sources[1],
        Source::Undo {
            seq: 1,
            saved: true,
            ..
        }
    ));

    // 5 s after: two.
    let far = merge(Vec::new(), vec![entry(id, T + 5000, Reason::Saved)], &saved);
    assert_eq!(shape(&far.points), owned(&[("u 1", 0), ("h Saved", 5000)]));

    // A change found on disk is never a save of the buffer's.
    let external = merge(
        Vec::new(),
        vec![entry(id, T + 800, Reason::External)],
        &saved,
    );
    assert_eq!(
        shape(&external.points),
        owned(&[("u 1", 0), ("h External", 800)])
    );

    // A state not saved at isn't the save, however near.
    let unsaved = tree(&[(1, T, false), (2, T + 60_000, false)], 2);
    let apart = merge(
        Vec::new(),
        vec![entry(id, T + 800, Reason::Saved)],
        &unsaved,
    );
    assert_eq!(shape(&apart.points), owned(&[("u 1", 0), ("h Saved", 800)]));
}

#[test]
fn caps_keep_the_newest() {
    let nodes: Vec<(u64, u64, bool)> = (1..=1200).map(|seq| (seq, T + seq * 10, false)).collect();
    // Newest first.
    let commits: Vec<FileCommit> = (0..1005)
        .map(|n| commit(&format!("{:07}", 1005 - n), T - n * 1000))
        .collect();

    let timeline = merge(commits, Vec::new(), &tree(&nodes, 1200));

    let undos: Vec<u64> = (timeline.points.iter())
        .filter_map(|point| match point.sources[..] {
            [Source::Undo { seq, .. }] => Some(seq),
            _ => None,
        })
        .collect();
    // The newest 1000 but the current state, 1200.
    assert_eq!(undos.len(), UNDO_LIMIT);
    assert_eq!(undos, (200..1200).collect::<Vec<_>>());
    let commits: Vec<&str> = (timeline.points.iter())
        .filter_map(|point| match &point.sources[..] {
            [Source::Commit { commit, .. }] => Some(commit.short.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(commits.len(), 1000);
    assert_eq!(commits.first(), Some(&"0000006"));
    assert_eq!(commits.last(), Some(&"0001005"));
}

#[test]
fn labels_say_what_each_point_is() {
    let id = entry_id();
    // Seconds since the epoch.
    let now: i64 = 1_765_200_000;
    let ms = |seconds_ago: i64| (now - seconds_ago) as u64 * 1000;
    let mut fix = commit("a1b2c3d", ms(3 * 24 * 3600));
    Arc::make_mut(&mut fix.commit).summary = String::from("Fix the parser");
    let saved_at = ms(24 * 3600 + 600);
    let points = merge(
        vec![fix],
        vec![
            Entry {
                len: 12 * 1024,
                ..entry(id, saved_at, Reason::Saved)
            },
            Entry {
                len: 300,
                ..entry(id, ms(9 * 24 * 3600), Reason::External)
            },
        ],
        &UndoTree {
            nodes: vec![UndoNode {
                seq: 42,
                parent: 41,
                transaction: transaction(),
                at_unix_ms: ms(120),
                inserted: 12,
                removed: 3,
                saves: Vec::new(),
                with: Vec::new(),
            }],
            current: 0,
            ..UndoTree::default()
        },
    )
    .points;
    let labels: Vec<String> = points.iter().map(|point| label(point, now)).collect();

    let external_at = time(ms(9 * 24 * 3600));
    assert_eq!(
        labels,
        [
            format!("Changed on disk · {} · 300 bytes", stamp(external_at)),
            String::from("a1b2c3d Fix the parser · Ada · 3 days ago"),
            format!("Saved · {} · 12 KiB", stamp(time(saved_at))),
            String::from("Change 42 · 2 minutes ago · +12 −3"),
        ]
    );
    let days: Vec<String> = points.iter().map(|point| day(point, now)).collect();
    let date = |at: SystemTime| stamp(at)[..10].to_owned();
    assert_eq!(
        days,
        [
            date(external_at),
            date(time(ms(3 * 24 * 3600))),
            String::from("Yesterday"),
            String::from("Today"),
        ]
    );
}

#[gpui::test]
async fn text_of_reads_each_source(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(cx, &[("a.txt", "one\n")]);
    let store_dir = tempfile::tempdir().unwrap();
    let store = LocalHistory::new(store_dir.path().join("history"));
    let installed = store.clone();
    cx.update(|_, cx| fe_gpui::pane_item::set_local_history(cx, Some(installed)));
    let tab = editor(&pane(&workbench, cx), cx);
    let path = tab.read_with(cx, |tab, _| tab.model().path().unwrap().to_owned());
    // Kept an hour ago, before any change.
    let at = SystemTime::now() - Duration::from_secs(3600);
    let recorded = store.record(&path, b"kept\r\nbefore\r\n", Reason::Saved, at);
    recorded.unwrap().expect("the entry is recorded");
    for text in ["two\n", "three\n"] {
        tab.update(cx, |tab, cx| {
            let model = tab.model_mut();
            model.sync_display();
            let mut buffer = model.buffer_mut();
            let end = buffer.len();
            buffer.edit([(end..end, text)], Origin::User).unwrap();
            drop(buffer);
            cx.notify();
        });
    }

    let read = workbench.update(cx, |workbench, cx| workbench.read_timeline(&path, &tab, cx));
    let timeline = read.await;
    // The entry, then change 1; change 2 is Now.
    let [entry, change] = &timeline.points[..] else {
        panic!("two points: {:?}", timeline.points);
    };
    assert!(matches!(entry.sources[..], [Source::History { .. }]));
    assert!(matches!(change.sources[..], [Source::Undo { seq: 1, .. }]));

    let entry_text = workbench.update(cx, |workbench, cx| {
        workbench.text_of(entry, &path, &tab, cx)
    });
    // Read as the local history browser reads it: rows end at `\n`.
    assert_eq!(
        entry_text.await,
        TextOf::Ready(String::from("kept\nbefore\n"))
    );
    let change_text = workbench.update(cx, |workbench, cx| {
        workbench.text_of(change, &path, &tab, cx)
    });
    assert_eq!(change_text.await, TextOf::Ready(String::from("one\ntwo\n")));
}
