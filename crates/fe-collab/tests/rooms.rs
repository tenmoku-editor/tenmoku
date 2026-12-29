//! [`LocalRooms`]: participants on one folder share documents, presence and
//! saves, each over its own ordered stream of events; a participant that
//! stops reading is ended without holding the room up.

mod support;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Barrier,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use fe_collab::{
    ChangeSet, DropReason, EndReason, LocalRooms, MAX_CHUNK, MAX_REVISIONS, MAX_TEXT, Peer, PeerId,
    Presence, Replica, RoomEvent, RoomHost, RoomSession,
};
use fe_text::Text;
use proptest::{
    strategy::{Strategy, ValueTree},
    test_runner::TestRunner,
};
use support::{change, changeset, raw_edits, string};

const WAIT: Duration = Duration::from_secs(10);

fn root() -> &'static Path {
    Path::new(if cfg!(windows) {
        "C:/work/project"
    } else {
        "/work/project"
    })
}

fn file(name: &str) -> PathBuf {
    root().join(name)
}

fn join(rooms: &LocalRooms, name: &str) -> RoomSession {
    let session = rooms.join(root(), name).expect("join");
    match next(&session) {
        RoomEvent::Joined { .. } => session,
        other => panic!("{name}'s first event: {other:?}"),
    }
}

fn next(session: &RoomSession) -> RoomEvent {
    (session.events.recv_timeout(WAIT))
        .unwrap_or_else(|error| panic!("participant {}: no event: {error}", session.me))
}

/// Opens `name` with `text`, returning the event that answers it.
fn open(session: &RoomSession, name: &str, text: &str, since: Option<u64>) -> RoomEvent {
    (session.ops)
        .open(&file(name), &Text::new(text), since)
        .expect("open");
    next(session)
}

/// Pushes `changes` against `base` and waits for the push's ack.
fn push_acked(session: &RoomSession, name: &str, base: u64, changes: Vec<ChangeSet>) -> u64 {
    (session.ops)
        .push(&file(name), base, changes, None)
        .expect("push");
    acked(session)
}

/// The revision of the next ack, past others' changes and comings and
/// goings.
fn acked(session: &RoomSession) -> u64 {
    loop {
        match next(session) {
            RoomEvent::Acked { rev, .. } => return rev,
            event @ (RoomEvent::Dropped { .. } | RoomEvent::Ended(_)) => {
                panic!("expected an ack: {event:?}")
            }
            _ => {}
        }
    }
}

/// The room's revision and text of `a.txt`, as a late joiner opens it.
fn room_text(rooms: &LocalRooms) -> (u64, String) {
    let late = join(rooms, "late");
    match open(&late, "a.txt", "", None) {
        RoomEvent::Opened {
            rev,
            text: Some(text),
            ..
        } => (rev, text.to_string()),
        other => panic!("a late joiner opens a.txt: {other:?}"),
    }
}

/// The others in the room, as a new joiner sees them.
fn peers(rooms: &LocalRooms) -> Vec<Peer> {
    let joiner = rooms.join(root(), "joiner").expect("join");
    match next(&joiner) {
        RoomEvent::Joined { peers } => peers,
        other => panic!("a joiner's first event: {other:?}"),
    }
}

fn presence_of(peers: &[Peer], id: PeerId) -> Presence {
    (peers.iter())
        .find(|peer| peer.id == id)
        .and_then(|peer| peer.presence.clone())
        .unwrap_or_else(|| panic!("{id}'s presence in {peers:?}"))
}

fn presence(name: &str, rev: u64, selections: Vec<(usize, usize)>) -> Presence {
    Presence {
        path: file(name),
        rev,
        selections,
        line: 1,
        top_line: 0.0,
        active: true,
    }
}

#[test]
fn two_participants_share_a_document() {
    let rooms = LocalRooms::new();
    let a = join(&rooms, "a");
    assert!(matches!(
        open(&a, "a.txt", "hello", None),
        RoomEvent::Opened {
            rev: 0,
            text: None,
            ..
        }
    ));
    let b = join(&rooms, "b");
    assert!(matches!(next(&a), RoomEvent::PeerJoined(peer) if peer.id == b.me && peer.name == "b"));
    let (rev, mut text) = match open(&b, "a.txt", "stale", None) {
        RoomEvent::Opened {
            rev,
            text: Some(text),
            ..
        } => (rev, text),
        other => panic!("b opens: {other:?}"),
    };
    assert_eq!((rev, text.to_string().as_str()), (0, "hello"));

    assert_eq!(
        push_acked(&a, "a.txt", 0, vec![change(&[(5..5, ", world")])]),
        1
    );
    let mut replica = Replica::new(rev);
    match next(&b) {
        RoomEvent::Changed {
            path,
            rev,
            by,
            changes,
            ..
        } => {
            assert_eq!((path, rev, by), (file("a.txt"), 1, a.me));
            text = replica.remote(rev, &changes).apply(&text);
        }
        other => panic!("b gets a's change: {other:?}"),
    }
    assert_eq!(text.to_string(), "hello, world");
    assert_eq!(replica.rev(), 1);

    // A change too large for one event goes as several revisions, and its
    // pusher gets one ack, for the last.
    let large = "y".repeat(2 * MAX_CHUNK + 1);
    assert_eq!(
        push_acked(&a, "a.txt", 1, vec![change(&[(0..0, &large)])]),
        4
    );
    for expected in 2..=4 {
        match next(&b) {
            RoomEvent::Changed { rev, changes, .. } => {
                assert_eq!(rev, expected);
                assert!(changes.inserted_len() <= MAX_CHUNK);
                text = replica.remote(rev, &changes).apply(&text);
            }
            other => panic!("b gets part of a's change: {other:?}"),
        }
    }
    assert_eq!(text.to_string(), format!("{large}hello, world"));
}

#[test]
fn colours_are_the_lowest_free_index() {
    let rooms = LocalRooms::new();
    let a = join(&rooms, "a");
    let b = rooms.join(root(), "b").expect("join");
    let joined = |event| match event {
        RoomEvent::PeerJoined(peer) => peer,
        other => panic!("expected a joiner: {other:?}"),
    };
    assert_eq!(joined(next(&a)).color, 1);
    match next(&b) {
        RoomEvent::Joined { peers } => {
            assert_eq!(peers.len(), 1);
            assert_eq!((peers[0].id, peers[0].color), (a.me, 0));
        }
        other => panic!("b joins: {other:?}"),
    }
    let b_id = b.me;
    drop(b);
    assert!(matches!(next(&a), RoomEvent::PeerLeft(id) if id == b_id));
    let _c = join(&rooms, "c");
    let c = joined(next(&a));
    assert_eq!((c.name.as_str(), c.color), ("c", 1));
}

#[test]
fn presence_is_mapped_to_the_current_revision() {
    let rooms = LocalRooms::new();
    let a = join(&rooms, "a");
    open(&a, "a.txt", "hello world", None);
    for base in 0..3 {
        push_acked(&a, "a.txt", base, vec![change(&[(0..0, "#")])]);
    }
    let b = join(&rooms, "b");
    next(&a); // B joined.
    assert!(matches!(
        open(&b, "a.txt", "", None),
        RoomEvent::Opened {
            rev: 3,
            text: Some(_),
            ..
        }
    ));
    // "###hello world": B selects "wo".
    (b.ops)
        .presence(presence("a.txt", 3, vec![(9, 11)]))
        .expect("presence");
    assert!(matches!(
        next(&a),
        RoomEvent::Presence { peer, presence } if peer == b.me && presence.selections == [(9, 11)]
    ));
    push_acked(&a, "a.txt", 3, vec![change(&[(0..0, "12345")])]);

    let joined = peers(&rooms);
    let b_presence = presence_of(&joined, b.me);
    assert_eq!(b_presence.rev, 4);
    assert_eq!(b_presence.selections, [(14, 16)]);
    assert!(
        (joined.iter()).any(|peer| peer.id == a.me && peer.presence.is_none()),
        "a never said where it was"
    );

    // A pushes against revision 4, not having seen B's "Y": A's cursor,
    // after its "X", moves past the "Y" too.
    let len = "12345###hello world".len();
    push_acked(&b, "a.txt", 4, vec![change(&[(0..0, "Y")])]);
    (a.ops)
        .push(
            &file("a.txt"),
            4,
            vec![change(&[(len..len, "X")])],
            Some(presence("a.txt", 4, vec![(len + 1, len + 1)])),
        )
        .expect("push");
    assert_eq!(acked(&a), 6);
    let a_presence = loop {
        if let RoomEvent::Presence { peer, presence } = next(&b)
            && peer == a.me
        {
            break presence;
        }
    };
    assert_eq!(a_presence.rev, 6);
    assert_eq!(a_presence.selections, [(len + 2, len + 2)]);
    assert_eq!(presence_of(&peers(&rooms), a.me), a_presence);

    // A batch longer than the history the room keeps still moves the
    // presences that were current before it.
    let shift = MAX_REVISIONS + 1;
    let many = (0..shift).map(|_| change(&[(0..0, "#")])).collect();
    let rev = push_acked(&a, "a.txt", 6, many);
    let joined = peers(&rooms);
    let a_presence = presence_of(&joined, a.me);
    assert_eq!(a_presence.rev, rev);
    assert_eq!(a_presence.selections, [(len + 2 + shift, len + 2 + shift)]);
    assert_eq!(
        presence_of(&joined, b.me).selections,
        [(15 + shift, 17 + shift)]
    );
}

#[test]
fn a_reopen_with_since_catches_up_with_changed_events() {
    let rooms = LocalRooms::new();
    let a = join(&rooms, "a");
    open(&a, "a.txt", "abc", None);
    let b = join(&rooms, "b");
    next(&a);
    open(&b, "a.txt", "", None);
    push_acked(&a, "a.txt", 0, vec![change(&[(3..3, "d")])]);
    push_acked(&a, "a.txt", 1, vec![change(&[(4..4, "e")])]);
    for _ in 0..2 {
        assert!(matches!(next(&b), RoomEvent::Changed { .. }));
    }
    b.ops.close(&file("a.txt")).expect("close");
    push_acked(&a, "a.txt", 2, vec![change(&[(0..1, "A")])]);

    match open(&b, "a.txt", "abcde", Some(2)) {
        RoomEvent::Opened {
            rev: 2, text: None, ..
        } => {}
        other => panic!("b reopens from 2: {other:?}"),
    }
    match next(&b) {
        RoomEvent::Changed {
            rev, by, changes, ..
        } => {
            assert_eq!((rev, by), (3, a.me));
            assert_eq!(changes, change(&[(0..1, "A")]));
        }
        other => panic!("b catches up: {other:?}"),
    }

    // Past the history the room keeps: the room's text in full.
    b.ops.close(&file("a.txt")).expect("close");
    let many = (0..MAX_REVISIONS + 1)
        .map(|_| change(&[(0..0, "x")]))
        .collect();
    let rev = push_acked(&a, "a.txt", 3, many);
    match open(&b, "a.txt", "Abcde", Some(3)) {
        RoomEvent::Opened {
            rev: opened,
            text: Some(text),
            ..
        } => {
            assert_eq!(opened, rev);
            assert!(text.to_string().ends_with("Abcde"));
        }
        other => panic!("b reopens from before the history: {other:?}"),
    }
}

#[test]
fn leaving_drops_documents_nobody_has_open_and_notifies_peer_left() {
    let rooms = LocalRooms::new();
    let a = join(&rooms, "a");
    open(&a, "shared.txt", "shared", None);
    open(&a, "alone.txt", "a's", None);
    let b = join(&rooms, "b");
    next(&a);
    open(&b, "shared.txt", "", None);

    let a_id = a.me;
    drop(a);
    assert!(matches!(next(&b), RoomEvent::PeerLeft(id) if id == a_id));
    // Nobody had alone.txt open any more: B's text starts it afresh.
    assert!(matches!(
        open(&b, "alone.txt", "b's", None),
        RoomEvent::Opened {
            rev: 0,
            text: None,
            ..
        }
    ));
    // B still has shared.txt open.
    let c = join(&rooms, "c");
    match open(&c, "shared.txt", "", None) {
        RoomEvent::Opened {
            text: Some(text), ..
        } => assert_eq!(text.to_string(), "shared"),
        other => panic!("c opens the shared document: {other:?}"),
    }

    // Closing drops it once nobody has it open.
    b.ops.close(&file("shared.txt")).expect("close");
    c.ops.close(&file("shared.txt")).expect("close");
    assert!(matches!(
        open(&c, "shared.txt", "c's", None),
        RoomEvent::Opened { text: None, .. }
    ));

    // The room goes when everyone has left: the next joiner is alone in a
    // fresh one.
    drop((b, c));
    let d = rooms.join(root(), "d").expect("join");
    assert!(matches!(next(&d), RoomEvent::Joined { peers } if peers.is_empty()));
    assert!(matches!(
        open(&d, "shared.txt", "d's", None),
        RoomEvent::Opened { text: None, .. }
    ));
    assert!(d.ops.close(&file("shared.txt")).is_ok());
}

#[test]
fn a_participant_that_falls_behind_is_ended_and_the_room_keeps_going() {
    let rooms = LocalRooms::new().with_queue_limit(4 << 10);
    let a = join(&rooms, "a");
    open(&a, "a.txt", "", None);
    let c = join(&rooms, "c");
    next(&a);
    open(&c, "a.txt", "", None);
    // B never reads an event.
    let slow = rooms.join(root(), "slow").expect("join");
    (slow.ops)
        .open(&file("a.txt"), &Text::default(), None)
        .expect("open");
    for watcher in [&a, &c] {
        assert!(matches!(next(watcher), RoomEvent::PeerJoined(peer) if peer.id == slow.me));
    }

    let line = format!("{}\n", "x".repeat(99));
    let mut text = Text::default();
    let mut replica = Replica::new(0);
    let mut slow_left = false;
    let mut a_saw_slow_leave = false;
    for base in 0..200 {
        (a.ops)
            .push(&file("a.txt"), base, vec![change(&[(0..0, &line)])], None)
            .expect("push");
        loop {
            match next(&a) {
                RoomEvent::Acked { .. } => break,
                RoomEvent::PeerLeft(id) if id == slow.me => a_saw_slow_leave = true,
                other => panic!("a: {other:?}"),
            }
        }
        loop {
            match next(&c) {
                RoomEvent::Changed { rev, changes, .. } => {
                    text = replica.remote(rev, &changes).apply(&text);
                    break;
                }
                RoomEvent::PeerLeft(id) if id == slow.me => slow_left = true,
                other => panic!("c: {other:?}"),
            }
        }
    }
    assert!(slow_left, "c saw the slow participant go");
    assert_eq!(text.len(), 200 * line.len());
    if !a_saw_slow_leave {
        a_saw_slow_leave = matches!(next(&a), RoomEvent::PeerLeft(id) if id == slow.me);
    }
    assert!(a_saw_slow_leave, "a saw the slow participant go");
    assert!(
        slow.ops.close(&file("a.txt")).is_err(),
        "the slow participant is out of the room"
    );

    // What it gets: an event the relay held, perhaps, then its end, then
    // nothing.
    let ended = (0..2).any(|_| matches!(next(&slow), RoomEvent::Ended(EndReason::FellBehind)));
    assert!(ended, "the slow participant was ended");
    assert!(slow.events.recv_timeout(WAIT).is_err());
}

#[test]
fn paths_outside_the_root_and_large_texts_are_dropped() {
    let rooms = LocalRooms::new();
    let a = join(&rooms, "a");
    let dropped = |path: &Path, text: &Text| {
        a.ops.open(path, text, None).expect("open");
        match next(&a) {
            RoomEvent::Dropped { path: at, reason } => {
                assert_eq!(at, path);
                reason
            }
            other => panic!("{}: {other:?}", path.display()),
        }
    };
    let small = Text::new("x");
    for path in [
        &root().with_file_name("elsewhere").join("a.txt"),
        &file("../elsewhere/a.txt"),
        root(),
        Path::new("project/a.txt"),
    ] {
        assert_eq!(dropped(path, &small), DropReason::NotUnderRoot, "{path:?}");
    }
    let large = Text::new(&"x".repeat(MAX_TEXT + 1));
    assert_eq!(dropped(&file("big.txt"), &large), DropReason::TooLarge);

    (a.ops)
        .push(
            Path::new("/etc/passwd"),
            0,
            vec![change(&[(0..0, "x")])],
            None,
        )
        .expect("push");
    assert!(matches!(
        next(&a),
        RoomEvent::Dropped {
            reason: DropReason::NotUnderRoot,
            ..
        }
    ));
    // Nothing was opened, so changes to it are stale.
    (a.ops)
        .push(&file("big.txt"), 0, vec![change(&[(0..0, "x")])], None)
        .expect("push");
    assert!(matches!(
        next(&a),
        RoomEvent::Dropped {
            reason: DropReason::Stale,
            ..
        }
    ));
    // Nor can pushes take a document past the limit.
    assert!(matches!(
        open(&a, "full.txt", &"x".repeat(MAX_TEXT), None),
        RoomEvent::Opened { text: None, .. }
    ));
    (a.ops)
        .push(&file("full.txt"), 0, vec![change(&[(0..0, "y")])], None)
        .expect("push");
    assert!(matches!(
        next(&a),
        RoomEvent::Dropped {
            reason: DropReason::TooLarge,
            ..
        }
    ));
    assert!(matches!(
        open(&a, "sub/ok.txt", "x", None),
        RoomEvent::Opened {
            rev: 0,
            text: None,
            ..
        }
    ));
}

/// One participant's copy of the document, as a client keeps it.
struct Copy {
    session: RoomSession,
    replica: Replica,
    text: Text,
}

impl Copy {
    fn push(&self, send: fe_collab::Send) {
        (self.session.ops)
            .push(&file("a.txt"), send.base, send.changes, None)
            .expect("push");
    }

    fn handle(&mut self, event: RoomEvent) {
        let (rev, check) = match event {
            RoomEvent::Changed {
                rev,
                changes,
                check,
                ..
            } => {
                let change = self.replica.remote(rev, &changes);
                assert!(change.fits(&self.text), "{change:?} on {:?}", self.text);
                self.text = change.apply(&self.text);
                (rev, check)
            }
            RoomEvent::Acked { rev, check, .. } => {
                if let Some(send) = self.replica.ack(rev) {
                    self.push(send);
                }
                (rev, check)
            }
            RoomEvent::PeerJoined(_) | RoomEvent::Presence { .. } => return,
            other => panic!("participant {}: {other:?}", self.session.me),
        };
        if let Some(hash) = check {
            assert!(
                self.replica.check(&self.text, rev, hash),
                "drifted at {rev}"
            );
        }
    }
}

#[test]
fn concurrent_pushes_from_three_participants_converge() {
    const EDITS: usize = 60;
    let mut runner = TestRunner::deterministic();
    let start = string(12).new_tree(&mut runner).expect("text").current();
    let edits: Vec<Vec<_>> = (0..3)
        .map(|_| {
            (proptest::collection::vec(raw_edits(3), EDITS))
                .new_tree(&mut runner)
                .expect("edits")
                .current()
        })
        .collect();

    let rooms = LocalRooms::new();
    let copies: Vec<Copy> = ["a", "b", "c"]
        .into_iter()
        .map(|name| {
            let session = join(&rooms, name);
            let (rev, text) = match open(&session, "a.txt", &start, None) {
                RoomEvent::Opened {
                    rev, text: None, ..
                } => (rev, Text::new(&start)),
                RoomEvent::Opened {
                    rev,
                    text: Some(text),
                    ..
                } => (rev, text),
                other => panic!("{name} opens: {other:?}"),
            };
            Copy {
                session,
                replica: Replica::new(rev),
                text,
            }
        })
        .collect();

    let latest = Arc::new(AtomicU64::new(0));
    let done = Arc::new(Barrier::new(3));
    let threads: Vec<_> = (copies.into_iter().zip(edits))
        .map(|(mut copy, edits)| {
            let (latest, done) = (latest.clone(), done.clone());
            std::thread::spawn(move || {
                for raw in edits {
                    let change = changeset(&copy.text.to_string(), &raw);
                    copy.text = change.apply(&copy.text);
                    if let Some(send) = copy.replica.local(change) {
                        copy.push(send);
                    }
                    while let Ok(event) = copy.session.events.try_recv() {
                        copy.handle(event);
                    }
                    std::thread::yield_now();
                }
                while !copy.replica.is_synchronized() {
                    let event = next(&copy.session);
                    copy.handle(event);
                }
                // Every push is applied once its sender is synchronized, so
                // the latest revision any of them is at is the room's last.
                latest.fetch_max(copy.replica.rev(), Ordering::SeqCst);
                done.wait();
                let last = latest.load(Ordering::SeqCst);
                while copy.replica.rev() < last {
                    let event = next(&copy.session);
                    copy.handle(event);
                }
                // Held until the late joiner has looked, so the document
                // stays open.
                (copy.session, copy.replica.rev(), copy.text.to_string())
            })
        })
        .collect();
    let results: Vec<(RoomSession, u64, String)> = (threads.into_iter())
        .map(|thread| thread.join().expect("participant thread"))
        .collect();

    let last = latest.load(Ordering::SeqCst);
    assert!(last > 0, "the edits made revisions");
    let (rev, room_text) = room_text(&rooms);
    assert_eq!(rev, last);
    for (session, rev, text) in results {
        assert_eq!(rev, last, "participant {}", session.me);
        assert_eq!(text, room_text, "participant {}", session.me);
    }
}

#[test]
fn a_large_change_concurrent_with_another_converges() {
    let rooms = LocalRooms::new();
    let a = join(&rooms, "a");
    open(&a, "a.txt", "ab", None);
    let b = join(&rooms, "b");
    next(&a);
    open(&b, "a.txt", "", None);
    // B inserts inside what A replaces, and the room applies it first.
    assert_eq!(push_acked(&b, "a.txt", 0, vec![change(&[(1..1, "Y")])]), 1);
    let (mut b_replica, mut b_text) = (Replica::new(1), Text::new("aYb"));

    // A's replacement is split only once it has moved past B's insert, as
    // A's replica moved the insert past it whole.
    let mine = change(&[(0..2, &"X".repeat(MAX_CHUNK + 1))]);
    let (mut a_replica, mut a_text) = (Replica::new(0), mine.apply(&Text::new("ab")));
    let send = a_replica.local(mine).expect("send");
    (a.ops)
        .push(&file("a.txt"), send.base, send.changes, None)
        .expect("push");
    loop {
        match next(&a) {
            RoomEvent::Changed { rev, changes, .. } => {
                a_text = a_replica.remote(rev, &changes).apply(&a_text);
            }
            RoomEvent::Acked { rev, .. } => {
                assert!(a_replica.ack(rev).is_none());
                break;
            }
            other => panic!("a: {other:?}"),
        }
    }
    assert_eq!(a_replica.rev(), 3, "a's replacement took two revisions");
    while b_replica.rev() < a_replica.rev() {
        match next(&b) {
            RoomEvent::Changed { rev, changes, .. } => {
                b_text = b_replica.remote(rev, &changes).apply(&b_text);
            }
            other => panic!("b: {other:?}"),
        }
    }
    let (rev, text) = room_text(&rooms);
    assert_eq!(rev, 3);
    assert_eq!(a_text.to_string(), text);
    assert_eq!(b_text.to_string(), text);
}

#[test]
fn a_batch_that_cancels_out_is_acknowledged() {
    let rooms = LocalRooms::new();
    let a = join(&rooms, "a");
    open(&a, "a.txt", "abc", None);
    let b = join(&rooms, "b");
    next(&a);
    open(&b, "a.txt", "", None);
    // B deletes "bc", and the room applies it first.
    push_acked(&b, "a.txt", 0, vec![change(&[(1..3, "")])]);

    // A deletes "a", which it sends, then "b", which waits behind it.
    let (mut replica, mut text) = (Replica::new(0), Text::new("abc"));
    let push = |send: fe_collab::Send| {
        (a.ops)
            .push(&file("a.txt"), send.base, send.changes, None)
            .expect("push");
    };
    for edit in [change(&[(0..1, "")]), change(&[(0..1, "")])] {
        text = edit.apply(&text);
        replica.local(edit).map(push);
    }
    // B's change takes the "b" from under A's waiting deletion, which comes
    // to nothing; the room acknowledges it all the same.
    let mut acks = 0;
    while !replica.is_synchronized() {
        match next(&a) {
            RoomEvent::Changed { rev, changes, .. } => {
                text = replica.remote(rev, &changes).apply(&text);
            }
            RoomEvent::Acked { rev, .. } => {
                acks += 1;
                replica.ack(rev).map(push);
            }
            other => panic!("a: {other:?}"),
        }
    }
    assert_eq!(acks, 2);
    assert_eq!((replica.rev(), text.to_string().as_str()), (2, ""));
    assert_eq!(push_acked(&a, "a.txt", 2, vec![change(&[(0..0, "z")])]), 3);
    assert_eq!(room_text(&rooms), (3, "z".to_owned()));
}

#[test]
fn malformed_offsets_are_refused_without_panicking() {
    let rooms = LocalRooms::new();
    let a = join(&rooms, "a");
    open(&a, "a.txt", "abc", None);
    let b = join(&rooms, "b");
    next(&a);

    // A range far past the text, inserting more than a chunk.
    let far = usize::MAX..usize::MAX;
    (a.ops)
        .push(
            &file("a.txt"),
            0,
            vec![change(&[(far, &"x".repeat(MAX_CHUNK + 1))])],
            None,
        )
        .expect("push");
    assert!(matches!(
        next(&a),
        RoomEvent::Dropped {
            reason: DropReason::Invalid,
            ..
        }
    ));

    // B's presence in a document nobody has open yet passes through as it
    // is; once someone opens it and edits, its offsets past the text are
    // dropped and its line kept.
    let wild = presence("new.txt", 0, vec![(usize::MAX, usize::MAX)]);
    b.ops.presence(wild.clone()).expect("presence");
    assert!(matches!(next(&a), RoomEvent::Presence { presence, .. } if presence == wild));
    open(&a, "new.txt", "abc", None);
    push_acked(&a, "new.txt", 0, vec![change(&[(0..0, "z")])]);
    let stored = presence_of(&peers(&rooms), b.me);
    assert_eq!((stored.rev, stored.line), (1, 1));
    assert!(stored.selections.is_empty());

    // Offsets past the text at a document's revision are dropped at once.
    (b.ops)
        .presence(presence("new.txt", 1, vec![(5, 5)]))
        .expect("presence");
    let shared = loop {
        if let RoomEvent::Presence { presence, .. } = next(&a) {
            break presence;
        }
    };
    assert!(shared.selections.is_empty());
}

#[test]
fn dropping_the_host_ends_everyone_with_closed() {
    let rooms = LocalRooms::new();
    let drained = join(&rooms, "drained");
    let pending = join(&rooms, "pending");
    assert!(matches!(next(&drained), RoomEvent::PeerJoined(_)));
    // Left unread when the host goes.
    (pending.ops)
        .open(&file("a.txt"), &Text::new("x"), None)
        .expect("open");
    drop(rooms);

    assert!(matches!(
        next(&drained),
        RoomEvent::Ended(EndReason::Closed)
    ));
    assert!(matches!(next(&pending), RoomEvent::Opened { .. }));
    assert!(matches!(
        next(&pending),
        RoomEvent::Ended(EndReason::Closed)
    ));
    for session in [&drained, &pending] {
        assert!(
            session.events.recv_timeout(WAIT).is_err(),
            "nothing follows"
        );
        assert!(session.ops.close(&file("a.txt")).is_err());
    }
}

#[test]
fn a_full_room_refuses_joiners_until_a_colour_is_free() {
    let rooms = LocalRooms::new();
    let mut sessions: Vec<RoomSession> = (0..=u8::MAX)
        .map(|ix| (rooms.join(root(), &format!("p{ix}"))).expect("join"))
        .collect();
    assert!(rooms.join(root(), "one too many").is_err());
    drop(sessions.remove(7));
    let _again = rooms.join(root(), "again").expect("a colour is free");
    let again = loop {
        if let RoomEvent::PeerJoined(peer) = next(&sessions[0])
            && peer.name == "again"
        {
            break peer;
        }
    };
    assert_eq!(again.color, 7);
}

#[test]
fn a_joiner_over_the_queue_limit_is_ended_at_once() {
    let rooms = LocalRooms::new().with_queue_limit(1);
    for name in ["one", "two", "one"] {
        let session = rooms.join(&root().with_file_name(name), "a").expect("join");
        assert!(matches!(
            next(&session),
            RoomEvent::Ended(EndReason::FellBehind)
        ));
        assert!(session.ops.close(&file("a.txt")).is_err());
    }
}
