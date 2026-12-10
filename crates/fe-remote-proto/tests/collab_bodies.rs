//! Channel 6's bodies round-trip through a frame, `decode_all` accepts
//! them on their channel, and a full `OpenedText` chunk, or the largest
//! peer an op may make, fits one frame.

use fe_remote_proto::window::MAX_DATA;
use fe_remote_proto::{
    CHUNK, CollabEvent, CollabOp, DiskStamp, DropReason, EndReason, HEADER, Kind, MAX_NAME,
    MAX_PATH, MAX_SELECTIONS, PathBytes, Time, WireChange, WirePeer, WirePresence, body, chan,
    decode_all, decode_frame, encode, encoded_len, read_frame,
};
use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fmt::Debug;

// `round_trip`, `path`, `text` and `stamp` are as body_roundtrip.rs has
// them (cut to what this file needs): that file's helpers aren't shared.

/// Encodes `value` as a `kind` frame on channel 6, which `decode_all`
/// accepts, and decodes it back both from a slice and from a reader.
fn round_trip<T>(kind: Kind, value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let id = 0x8000_0007;
    let frame = encode(kind, chan::COLLAB, id, value).unwrap();
    assert_eq!(encoded_len(value).unwrap(), frame.len() - HEADER);
    let headers = decode_all(&frame).unwrap();
    assert_eq!(headers.len(), 1);
    assert_eq!(
        (headers[0].kind, headers[0].chan, headers[0].id),
        (kind, chan::COLLAB, id)
    );
    let (header, bytes, rest) = decode_frame(&frame).unwrap();
    assert!(rest.is_empty());
    assert_eq!(&body::<T>(&header, bytes).unwrap(), value);
    let (header, bytes) = read_frame(&mut frame.as_slice()).unwrap().unwrap();
    assert_eq!(&body::<T>(&header, &bytes).unwrap(), value);
}

fn path() -> impl Strategy<Value = PathBytes> {
    vec(any::<u8>(), 0..48).prop_map(PathBytes)
}

fn text() -> impl Strategy<Value = String> {
    "\\PC{0,24}"
}

fn stamp() -> impl Strategy<Value = DiskStamp> {
    let time = (any::<i64>(), 0u32..1_000_000_000).prop_map(|(secs, nanos)| Time { secs, nanos });
    (any::<u64>(), time, any::<u64>(), any::<u64>()).prop_map(|(len, modified, dev, ino)| {
        DiskStamp {
            len,
            modified,
            dev,
            ino,
        }
    })
}

fn change() -> impl Strategy<Value = WireChange> {
    vec((any::<u64>(), any::<u64>(), text()), 0..4).prop_map(|edits| WireChange { edits })
}

fn presence() -> impl Strategy<Value = WirePresence> {
    (
        path(),
        any::<u64>(),
        vec((any::<u64>(), any::<u64>()), 0..4),
        any::<u32>(),
        -1e9f32..1e9,
        any::<bool>(),
    )
        .prop_map(
            |(path, rev, selections, line, top_line, active)| WirePresence {
                path,
                rev,
                selections,
                line,
                top_line,
                active,
            },
        )
}

fn peer() -> impl Strategy<Value = WirePeer> {
    (any::<u64>(), text(), any::<u8>(), option::of(presence())).prop_map(
        |(id, name, color, presence)| WirePeer {
            id,
            name,
            color,
            presence,
        },
    )
}

fn op() -> impl Strategy<Value = CollabOp> {
    prop_oneof![
        (path(), text()).prop_map(|(root, name)| CollabOp::Join { root, name }),
        (any::<u64>(), path(), option::of(any::<u64>()), any::<u64>()).prop_map(
            |(me, path, since, len)| CollabOp::Open {
                me,
                path,
                since,
                len
            }
        ),
        (any::<u64>(), path()).prop_map(|(me, path)| CollabOp::Close { me, path }),
        (
            any::<u64>(),
            path(),
            any::<u64>(),
            vec(change(), 0..3),
            option::of(presence())
        )
            .prop_map(|(me, path, base, changes, selection)| CollabOp::Push {
                me,
                path,
                base,
                changes,
                selection,
            }),
        (any::<u64>(), presence()).prop_map(|(me, presence)| CollabOp::Presence { me, presence }),
        (any::<u64>(), path(), any::<u64>(), stamp()).prop_map(|(me, path, rev, stamp)| {
            CollabOp::Saved {
                me,
                path,
                rev,
                stamp,
            }
        }),
    ]
}

fn drop_reason() -> impl Strategy<Value = DropReason> {
    prop_oneof![
        Just(DropReason::Stale),
        Just(DropReason::Invalid),
        Just(DropReason::TooLarge),
        Just(DropReason::NotUnderRoot),
    ]
}

fn event() -> impl Strategy<Value = CollabEvent> {
    prop_oneof![
        (any::<u64>(), vec(peer(), 0..3), any::<u32>())
            .prop_map(|(me, peers, more)| CollabEvent::Joined { me, peers, more }),
        vec(peer(), 0..3).prop_map(CollabEvent::MorePeers),
        peer().prop_map(CollabEvent::PeerJoined),
        any::<u64>().prop_map(CollabEvent::PeerLeft),
        (path(), any::<u64>(), option::of(any::<u64>()))
            .prop_map(|(path, rev, len)| CollabEvent::Opened { path, rev, len }),
        vec(any::<u8>(), 0..64).prop_map(CollabEvent::OpenedText),
        (
            path(),
            any::<u64>(),
            any::<u64>(),
            change(),
            option::of(any::<u64>()),
            any::<u32>()
        )
            .prop_map(
                |(path, rev, by, changes, check, more)| CollabEvent::Changed {
                    path,
                    rev,
                    by,
                    changes,
                    check,
                    more,
                }
            ),
        change().prop_map(CollabEvent::MoreEdits),
        (path(), any::<u64>(), option::of(any::<u64>()))
            .prop_map(|(path, rev, check)| CollabEvent::Acked { path, rev, check }),
        (any::<u64>(), presence())
            .prop_map(|(peer, presence)| CollabEvent::Presence { peer, presence }),
        (path(), any::<u64>(), any::<u64>(), stamp()).prop_map(|(path, rev, by, stamp)| {
            CollabEvent::Saved {
                path,
                rev,
                by,
                stamp,
            }
        }),
        (path(), drop_reason()).prop_map(|(path, reason)| CollabEvent::Dropped { path, reason }),
        prop_oneof![Just(EndReason::FellBehind), Just(EndReason::Closed)]
            .prop_map(CollabEvent::Ended),
    ]
}

proptest! {
    #[test]
    fn a_collab_request_round_trips(v in op()) {
        round_trip(Kind::Request, &v);
    }

    #[test]
    fn a_collab_event_round_trips(v in event()) {
        round_trip(Kind::Data, &v);
    }
}

/// Every variant, so one the strategies miss still round-trips once.
#[test]
fn every_variant_round_trips() {
    let path = PathBytes::from("/home/me/app/src/a\u{e9}.rs");
    let stamp = DiskStamp {
        len: 7,
        modified: Time {
            secs: -3,
            nanos: 999_999_999,
        },
        dev: 1,
        ino: u64::MAX,
    };
    let presence = WirePresence {
        path: path.clone(),
        rev: 4,
        selections: vec![(0, 3), (9, 9)],
        line: 2,
        top_line: 0.5,
        active: true,
    };
    let change = WireChange {
        edits: vec![(0, 2, "é\n".into()), (5, 5, String::new())],
    };
    let peer = WirePeer {
        id: 2,
        name: "Ana".into(),
        color: 255,
        presence: Some(presence.clone()),
    };
    let ops = [
        CollabOp::Join {
            root: PathBytes(vec![b'/', 0xff]),
            name: "Ana".into(),
        },
        CollabOp::Open {
            me: 1,
            path: path.clone(),
            since: Some(3),
            len: u64::MAX,
        },
        CollabOp::Close {
            me: 1,
            path: path.clone(),
        },
        CollabOp::Push {
            me: 1,
            path: path.clone(),
            base: 3,
            changes: vec![change.clone(), WireChange::default()],
            selection: Some(presence.clone()),
        },
        CollabOp::Presence {
            me: 1,
            presence: presence.clone(),
        },
        CollabOp::Saved {
            me: 1,
            path: path.clone(),
            rev: 3,
            stamp,
        },
    ];
    for op in &ops {
        round_trip(Kind::Request, op);
    }
    let events = [
        CollabEvent::Joined {
            me: 1,
            peers: vec![peer.clone()],
            more: 1,
        },
        CollabEvent::MorePeers(vec![peer.clone()]),
        CollabEvent::PeerJoined(peer),
        CollabEvent::PeerLeft(2),
        CollabEvent::Opened {
            path: path.clone(),
            rev: 0,
            len: Some(3),
        },
        CollabEvent::OpenedText(vec![0xe2, 0x82]),
        CollabEvent::Changed {
            path: path.clone(),
            rev: 5,
            by: 2,
            changes: change.clone(),
            check: Some(u64::MAX),
            more: u32::MAX,
        },
        CollabEvent::MoreEdits(change),
        CollabEvent::Acked {
            path: path.clone(),
            rev: 5,
            check: None,
        },
        CollabEvent::Presence { peer: 2, presence },
        CollabEvent::Saved {
            path: path.clone(),
            rev: 5,
            by: 2,
            stamp,
        },
        CollabEvent::Dropped {
            path,
            reason: DropReason::NotUnderRoot,
        },
        CollabEvent::Ended(EndReason::FellBehind),
    ];
    for event in &events {
        round_trip(Kind::Data, event);
    }
}

#[test]
fn a_full_opened_text_chunk_fits_one_frame() {
    let chunk = CollabEvent::OpenedText(vec![0xa5; CHUNK]);
    let len = encoded_len(&chunk).unwrap();
    assert!(len <= MAX_DATA, "{len} bytes");
    round_trip(Kind::Data, &chunk);
}

/// A peer with the longest name and path an op may give, and the most
/// selections, each at the widest offsets, fits one frame, whether it
/// joins or moves: a server can split only a list of peers or of edits.
#[test]
fn the_largest_peer_fits_one_frame() {
    let presence = WirePresence {
        path: PathBytes(vec![0xff; MAX_PATH]),
        rev: u64::MAX,
        selections: vec![(u64::MAX, u64::MAX); MAX_SELECTIONS],
        line: u32::MAX,
        top_line: f32::MAX,
        active: true,
    };
    let peer = WirePeer {
        id: u64::MAX,
        name: "\u{10ffff}".repeat(MAX_NAME / 4),
        color: u8::MAX,
        presence: Some(presence.clone()),
    };
    assert_eq!(peer.name.len(), MAX_NAME);
    for event in [
        CollabEvent::PeerJoined(peer.clone()),
        CollabEvent::Joined {
            me: u64::MAX,
            peers: vec![peer],
            more: u32::MAX,
        },
        CollabEvent::Presence {
            peer: u64::MAX,
            presence,
        },
    ] {
        let len = encoded_len(&event).unwrap();
        assert!(len <= CHUNK, "{len} bytes");
    }
}
