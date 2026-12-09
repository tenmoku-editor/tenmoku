//! Replicas and an authority under concurrent edits: every replica ends with
//! the authority's text, through plain texts and through real buffers whose
//! users' undo stays their own; and the authority refuses a base it no
//! longer has the history for.

mod support;

use std::collections::VecDeque;

use fe_buffer::{Buffer, BufferEvent, Origin, Subscription, undo_store::text_hash};
use fe_collab::{Applied, Authority, ChangeSet, Refused, Replica, Send};
use fe_text::Text;
use proptest::prelude::*;
use support::{change, changeset, raw_edits, string};

/// What the authority sends a participant.
enum Down {
    Remote(Applied),
    /// The participant's batch was applied, the last of it as `rev`.
    Ack {
        rev: u64,
        check: Option<u64>,
    },
}

/// One participant: its replica and text, and its two channels, each
/// delivering in order.
struct Participant {
    replica: Replica,
    text: Text,
    up: VecDeque<Send>,
    down: VecDeque<Down>,
}

struct Room {
    authority: Authority,
    participants: Vec<Participant>,
}

impl Room {
    fn new(text: &str, participants: usize) -> Self {
        Self {
            authority: Authority::new(Text::new(text)),
            participants: (0..participants)
                .map(|_| Participant {
                    replica: Replica::new(0),
                    text: Text::new(text),
                    up: VecDeque::new(),
                    down: VecDeque::new(),
                })
                .collect(),
        }
    }

    fn edit(&mut self, who: usize, raw: &[((usize, usize), String)]) {
        let participant = &mut self.participants[who];
        let change = changeset(&participant.text.to_string(), raw);
        participant.text = change.apply(&participant.text);
        participant.up.extend(participant.replica.local(change));
    }

    /// Delivers `who`'s next send to the authority. Returns whether there
    /// was one.
    fn send(&mut self, who: usize) -> bool {
        let Some(send) = self.participants[who].up.pop_front() else {
            return false;
        };
        let applied = (self.authority.receive(send.base, send.changes))
            .expect("the history reaches back to every base");
        let last = applied.last().expect("a send has changes");
        let ack = Down::Ack {
            rev: last.rev,
            check: last.check,
        };
        for (ix, participant) in self.participants.iter_mut().enumerate() {
            if ix != who {
                (participant.down).extend(applied.iter().cloned().map(Down::Remote));
            }
        }
        self.participants[who].down.push_back(ack);
        true
    }

    /// Delivers the authority's next message to `who`. Returns whether there
    /// was one.
    fn receive(&mut self, who: usize) -> bool {
        let participant = &mut self.participants[who];
        let Some(down) = participant.down.pop_front() else {
            return false;
        };
        let (rev, check) = match down {
            Down::Remote(applied) => {
                let change = participant.replica.remote(applied.rev, &applied.changes);
                assert!(
                    change.fits(&participant.text),
                    "{change:?} on {:?}",
                    participant.text
                );
                participant.text = change.apply(&participant.text);
                (applied.rev, applied.check)
            }
            Down::Ack { rev, check } => {
                participant.up.extend(participant.replica.ack(rev));
                (rev, check)
            }
        };
        if let Some(hash) = check {
            assert!(
                participant.replica.check(&participant.text, rev, hash),
                "replica {who} drifted at {rev}"
            );
        }
        true
    }

    /// Delivers everything until nothing is left to send.
    fn quiesce(&mut self) {
        loop {
            let mut moved = false;
            for who in 0..self.participants.len() {
                while self.send(who) {
                    moved = true;
                }
                while self.receive(who) {
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
    }
}

#[derive(Clone, Debug)]
enum Step {
    Edit(usize, Vec<((usize, usize), String)>),
    Send(usize),
    Receive(usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        2 => (0..3usize, raw_edits(3)).prop_map(|(who, raw)| Step::Edit(who, raw)),
        1 => (0..3usize).prop_map(Step::Send),
        2 => (0..3usize).prop_map(Step::Receive),
    ]
}

proptest! {
    #[test]
    fn three_replicas_converge_under_random_schedules(
        text in string(12),
        steps in proptest::collection::vec(step(), 1..400),
    ) {
        let mut room = Room::new(&text, 3);
        for step in steps {
            match step {
                Step::Edit(who, raw) => room.edit(who, &raw),
                Step::Send(who) => {
                    room.send(who);
                }
                Step::Receive(who) => {
                    room.receive(who);
                }
            }
        }
        room.quiesce();
        let expected = room.authority.text().to_string();
        let (rev, hash) = (room.authority.rev(), text_hash(room.authority.text()));
        for (who, participant) in room.participants.iter().enumerate() {
            prop_assert_eq!(participant.text.to_string(), expected.clone(), "replica {}", who);
            prop_assert!(participant.replica.is_synchronized());
            prop_assert_eq!(participant.replica.rev(), rev);
            prop_assert!(participant.replica.check(&participant.text, rev, hash));
        }
    }
}

/// The changes `buffer`'s own users made since the last call: its batches
/// not from a peer.
fn local_changes(events: &Subscription) -> Vec<ChangeSet> {
    (events.drain().into_iter())
        .filter_map(|event| match event {
            BufferEvent::Edited {
                origin,
                edits,
                text,
                ..
            } if !matches!(origin, Origin::Peer(_)) => Some(ChangeSet::from_batch(&edits, &text)),
            _ => None,
        })
        .collect()
}

/// Applies a peer's change, as the authority applied it, to `buffer`.
fn apply_remote(buffer: &mut Buffer, replica: &mut Replica, applied: &Applied, peer: &str) {
    let change = replica.remote(applied.rev, &applied.changes);
    buffer.edit(change.edits().iter().cloned(), Origin::Peer(peer.into()));
}

/// Sends `buffer`'s local changes; nothing else may be in flight.
fn send(authority: &mut Authority, replica: &mut Replica, events: &Subscription) -> Vec<Applied> {
    let mut sent = None;
    for change in local_changes(events) {
        sent = sent.or(replica.local(change));
    }
    let Send { base, changes } = sent.expect("a change to send");
    authority.receive(base, changes).unwrap()
}

#[test]
fn replicas_apply_through_a_buffer_with_the_peer_origin() {
    let text = "hello world";
    let mut authority = Authority::new(Text::new(text));
    let (mut ada, mut bo) = (Buffer::new(text), Buffer::new(text));
    let (ada_events, bo_events) = (ada.subscribe(), bo.subscribe());
    let (mut ada_replica, mut bo_replica) = (Replica::new(0), Replica::new(0));

    // Both type at once: Ada at the start, Bo over "world".
    ada.edit([(0..0, "well, ")], Origin::User);
    bo.edit([(6..11, "there")], Origin::User);
    let from_ada = send(&mut authority, &mut ada_replica, &ada_events);
    let from_bo = send(&mut authority, &mut bo_replica, &bo_events);

    // Ada's went first: she hears it acknowledged, then Bo's. Bo hears Ada's
    // while his own is in flight.
    assert_eq!(ada_replica.ack(from_ada[0].rev), None);
    apply_remote(&mut ada, &mut ada_replica, &from_bo[0], "bo");
    apply_remote(&mut bo, &mut bo_replica, &from_ada[0], "ada");
    assert_eq!(bo_replica.ack(from_bo[0].rev), None);
    assert_eq!(authority.text().to_string(), "well, hello there");
    assert_eq!(ada.text().to_string(), "well, hello there");
    assert_eq!(bo.text().to_string(), "well, hello there");
    assert!(local_changes(&ada_events).is_empty());
    assert!(local_changes(&bo_events).is_empty());

    // Ada's undo takes back her own edit, not Bo's, and Bo gets it.
    (ada.undo(|origin| *origin == Origin::User))
        .unwrap()
        .expect("Ada's edit to undo");
    assert_eq!(ada.text().to_string(), "hello there");
    let undone = send(&mut authority, &mut ada_replica, &ada_events);
    assert_eq!(ada_replica.ack(undone[0].rev), None);
    apply_remote(&mut bo, &mut bo_replica, &undone[0], "ada");
    assert_eq!(authority.text().to_string(), "hello there");
    assert_eq!(bo.text().to_string(), "hello there");
    assert_eq!(ada_replica.rev(), authority.rev());
    assert_eq!(bo_replica.rev(), authority.rev());

    // Bo's own undo still works: the peer edit didn't touch his text.
    (bo.undo(|origin| *origin == Origin::User))
        .unwrap()
        .expect("Bo's edit to undo");
    assert_eq!(bo.text().to_string(), "hello world");
}

#[test]
fn a_base_older_than_the_history_is_stale() {
    let mut authority = Authority::new(Text::new("abc")).with_limits(3, usize::MAX);
    for _ in 0..5 {
        authority
            .receive(authority.rev(), vec![change(&[(0..0, "x")])])
            .unwrap();
    }
    assert_eq!(authority.rev(), 5);
    let insert = || vec![change(&[(3..3, "!")])];
    assert_eq!(authority.receive(1, insert()), Err(Refused::Stale));
    assert_eq!(authority.receive(6, insert()), Err(Refused::Stale));
    assert_eq!(authority.changes_since(1), None);
    assert_eq!(
        authority.map_offset_since(1, 0, fe_buffer::Bias::Left),
        None
    );
    assert_eq!(authority.text().to_string(), "xxxxxabc");

    // Revision 2's text was "xxabc"; the three changes since catch it up.
    let caught_up = (authority.changes_since(2).unwrap().iter())
        .fold(Text::new("xxabc"), |text, (_, change)| change.apply(&text));
    assert_eq!(caught_up.to_string(), "xxxxxabc");
    let applied = authority.receive(2, insert()).unwrap();
    assert_eq!(applied[0].rev, 6);
    assert_eq!(authority.text().to_string(), "xxxxxa!bc");

    // A change bigger than the byte limit leaves no history at all.
    let mut authority = Authority::new(Text::new("abc")).with_limits(1_000, 4_096);
    let big = "x".repeat(5_000);
    authority.receive(0, vec![change(&[(0..0, &big)])]).unwrap();
    assert_eq!(authority.receive(0, insert()), Err(Refused::Stale));
    assert!(authority.receive(1, insert()).is_ok());
}

#[test]
fn a_change_outside_its_base_is_invalid_and_changes_nothing() {
    let mut authority = Authority::new(Text::new("a世c"));
    let refused = |authority: &mut Authority, base, change: ChangeSet| {
        let (rev, text) = (authority.rev(), authority.text().to_string());
        assert_eq!(
            authority.receive(base, vec![change.clone()]),
            Err(Refused::Invalid),
            "{change:?}"
        );
        assert_eq!((authority.rev(), authority.text().to_string()), (rev, text));
    };
    // Past the end, given in either order, and off a char boundary.
    refused(&mut authority, 0, change(&[(4..6, "x")]));
    #[expect(clippy::reversed_empty_ranges, reason = "a sender may give one")]
    let reversed = 6..4;
    refused(&mut authority, 0, change(&[(reversed, "x")]));
    refused(&mut authority, 0, change(&[(2..2, "x")]));

    authority
        .receive(0, vec![change(&[(0..0, "pre ")])])
        .unwrap();
    // The same against base 0, with a change since: checked against the text
    // it was made for, so an offset at the very end of usize can't overflow
    // the transform.
    refused(&mut authority, 0, change(&[(6..6, "x")]));
    refused(&mut authority, 0, change(&[(usize::MAX..usize::MAX, "x")]));
    refused(&mut authority, 0, change(&[(2..2, "x")]));
    // A batch is refused whole: here its second change is past the end of the
    // text the first left.
    let (rev, text) = (authority.rev(), authority.text().to_string());
    let batch = vec![change(&[(0..5, "")]), change(&[(1..1, "x")])];
    assert_eq!(authority.receive(0, batch), Err(Refused::Invalid));
    assert_eq!((authority.rev(), authority.text().to_string()), (rev, text));

    // In bounds, it applies past the change since.
    authority.receive(0, vec![change(&[(5..5, "!")])]).unwrap();
    assert_eq!(authority.text().to_string(), "pre a世c!");
}

#[test]
fn line_endings_become_line_feeds_as_in_a_buffer() {
    let crlf = change(&[(0..0, "one\r\ntwo\rthree")]);
    assert_eq!(crlf.edits()[0].1.as_ref(), "one\ntwo\nthree");

    let mut authority = Authority::new(Text::new("end"));
    let mut buffer = Buffer::new("end");
    let mut replica = Replica::new(0);
    let applied = authority.receive(0, vec![crlf]).unwrap();
    let change = replica.remote(applied[0].rev, &applied[0].changes);
    buffer.edit(change.edits().iter().cloned(), Origin::Peer("ada".into()));
    assert_eq!(authority.text().to_string(), "one\ntwo\nthreeend");
    assert_eq!(buffer.text().to_string(), authority.text().to_string());
}
