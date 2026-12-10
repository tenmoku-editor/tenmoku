//! Channel 6 (live pairing § 2.2, § 2.4): two links served with clones of
//! one `Config`, as two clients of one daemon, join one room per folder
//! and see each other's edits, presence and texts, each join stream in
//! order. A link acts only for the participants it joined, and an op it
//! cancels before its turn never applies. Ops over the protocol's limits
//! are refused, and an event too big for one frame goes in several.

#![cfg(unix)]

mod common;

use fe_remote_proto::window::MIN_WINDOW;
use fe_remote_proto::{
    CHUNK, CollabEvent, CollabOp, EndReason, Event, IoKind, MAX_NAME, MAX_PATH, MAX_SELECTIONS,
    Mux, PathBytes, Status, Stream, WireChange, WirePeer, WirePresence, chan,
};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
use tenmoku_server::{Config, serve};

const ROOT: &str = "/home/me/app";
const FILE: &str = "/home/me/app/src/main.rs";
const OTHER: &str = "/home/me/app/src/lib.rs";
/// How long a test waits on what a hang would never send.
const PATIENCE: Duration = Duration::from_secs(30);

/// One client of the daemon `config` stands for, and its socket, which
/// shutting down drops the link.
struct Client {
    mux: Mux,
    cut: UnixStream,
}

fn connect(config: &Config, client: fe_remote_proto::Config) -> Client {
    let (client_end, server_end) = UnixStream::pair().unwrap();
    let server = tenmoku_server::socket_link(server_end).unwrap();
    let config = config.clone();
    thread::spawn(move || serve(server, config));
    let cut = client_end.try_clone().unwrap();
    let link = tenmoku_server::socket_link(client_end).unwrap();
    let (mux, _) = common::handshake(link, client, None).unwrap();
    Client { mux, cut }
}

fn client(config: &Config) -> Client {
    connect(config, common::client_config())
}

/// A participant: its id and its join stream.
struct Joined {
    me: u64,
    events: Stream,
}

impl Client {
    /// Joins the room on [`ROOT`] as `name`, and takes its `Joined` and
    /// any `MorePeers` after it.
    fn join(&self, name: &str) -> (Joined, Vec<WirePeer>) {
        let op = CollabOp::Join {
            root: PathBytes::from(ROOT),
            name: name.into(),
        };
        let mut events = self.mux.request(chan::COLLAB, &op).unwrap();
        match next(&mut events) {
            CollabEvent::Joined {
                me,
                mut peers,
                more,
            } => {
                for _ in 0..more {
                    match next(&mut events) {
                        CollabEvent::MorePeers(more) => peers.extend(more),
                        ev => panic!("{ev:?}"),
                    }
                }
                (Joined { me, events }, peers)
            }
            ev => panic!("{ev:?}"),
        }
    }

    /// Starts opening `path` as `me`, its text `len` bytes, to send after.
    fn start_open(&self, me: u64, path: &str, len: usize) -> Stream {
        let op = CollabOp::Open {
            me,
            path: PathBytes::from(path),
            since: None,
            len: len as u64,
        };
        self.mux.request(chan::COLLAB, &op).unwrap()
    }

    /// Sends `op` and waits for its `End`.
    fn op(&self, op: &CollabOp) -> Status {
        end(&mut self.mux.request(chan::COLLAB, op).unwrap())
    }

    /// Opens [`FILE`] as `me`, uploading `text`.
    fn open(&self, me: u64, text: &str) -> Status {
        let mut stream = self.start_open(me, FILE, text.len());
        for chunk in text.as_bytes().chunks(CHUNK) {
            // A refused open ends before its text is all in.
            if stream
                .send(&CollabEvent::OpenedText(chunk.to_vec()))
                .is_err()
            {
                break;
            }
        }
        end(&mut stream)
    }

    /// Pushes one change to [`FILE`] as `me`.
    fn push(&self, me: u64, base: u64, edits: Vec<(u64, u64, String)>) -> Status {
        self.op(&CollabOp::Push {
            me,
            path: PathBytes::from(FILE),
            base,
            changes: vec![WireChange { edits }],
            selection: None,
        })
    }
}

/// The next event on a join stream, which mustn't have ended.
fn next(stream: &mut Stream) -> CollabEvent {
    match stream.recv() {
        Some(Event::Data(bytes)) => stream.decode(&bytes).unwrap(),
        ev => panic!("{ev:?}"),
    }
}

/// What a request ends with, after any data still on its way.
fn end(stream: &mut Stream) -> Status {
    loop {
        match stream.recv() {
            Some(Event::Data(_)) => {}
            Some(Event::End(status)) => return status,
            None => panic!("the request ended without an End"),
        }
    }
}

fn refused(status: &Status) -> bool {
    matches!(status, Status::Error(e) if e.kind == IoKind::NotFound)
}

fn over_limits(status: &Status) -> bool {
    matches!(status, Status::Error(e) if e.kind == IoKind::InvalidInput)
}

/// What `make` gives on a thread of its own, or a panic once [`PATIENCE`]
/// is out.
fn within<T: Send + 'static>(what: &str, make: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(make());
    });
    rx.recv_timeout(PATIENCE)
        .unwrap_or_else(|_| panic!("{what} hung"))
}

/// `text` with `edits`, ranges in it in order, applied.
fn apply(text: &str, edits: &[(u64, u64, String)]) -> String {
    let mut text = text.to_owned();
    for (start, end, with) in edits.iter().rev() {
        text.replace_range(*start as usize..*end as usize, with);
    }
    text
}

fn presence(line: u32) -> WirePresence {
    WirePresence {
        path: PathBytes::from(FILE),
        rev: 0,
        selections: vec![(0, 0)],
        line,
        top_line: 0.0,
        active: true,
    }
}

/// A and B in the room on [`ROOT`], with [`FILE`] open at revision 0 with
/// `text`, opened by A, each join stream past its `Opened`.
fn pair(a: &Client, b: &Client, text: &str) -> (Joined, Joined) {
    let (mut ana, _) = a.join("Ana");
    let (mut bo, _) = b.join("Bo");
    assert!(matches!(next(&mut ana.events), CollabEvent::PeerJoined(_)));
    assert_eq!(a.open(ana.me, text), Status::Ok);
    assert_eq!(
        next(&mut ana.events),
        CollabEvent::Opened {
            path: PathBytes::from(FILE),
            rev: 0,
            len: None,
        }
    );
    assert_eq!(b.open(bo.me, ""), Status::Ok);
    match next(&mut bo.events) {
        CollabEvent::Opened { rev: 0, len, .. } => {
            assert_eq!(len, Some(text.len() as u64));
            let mut got = Vec::new();
            while got.len() < text.len() {
                match next(&mut bo.events) {
                    CollabEvent::OpenedText(chunk) => got.extend(chunk),
                    ev => panic!("{ev:?}"),
                }
            }
            assert_eq!(got, text.as_bytes());
        }
        ev => panic!("{ev:?}"),
    }
    (ana, bo)
}

#[test]
fn two_links_join_one_room_and_see_each_other() {
    let config = Config::default();
    let (a, b) = (client(&config), client(&config));
    let (mut ana, peers) = a.join("Ana");
    assert_eq!(peers, []);
    let (bo, peers) = b.join("Bo");
    assert_eq!(peers.len(), 1);
    assert_eq!((peers[0].id, peers[0].name.as_str()), (ana.me, "Ana"));
    assert_ne!(bo.me, ana.me);
    match next(&mut ana.events) {
        CollabEvent::PeerJoined(peer) => {
            assert_eq!((peer.id, peer.name.as_str()), (bo.me, "Bo"));
            assert_ne!(peer.color, peers[0].color);
        }
        ev => panic!("{ev:?}"),
    }
}

#[test]
fn a_push_is_acked_to_its_sender_and_changed_for_the_other() {
    let config = Config::default();
    let (a, b) = (client(&config), client(&config));
    let (mut ana, mut bo) = pair(&a, &b, "fn main() {}\n");
    assert_eq!(a.push(ana.me, 0, vec![(0, 0, "pub ".into())]), Status::Ok);
    assert_eq!(a.push(ana.me, 1, vec![(16, 16, "\n".into())]), Status::Ok);
    assert_eq!(
        a.op(&CollabOp::Presence {
            me: ana.me,
            presence: presence(2),
        }),
        Status::Ok
    );
    for rev in [1, 2] {
        assert!(
            matches!(next(&mut ana.events), CollabEvent::Acked { rev: r, .. } if r == rev),
            "rev {rev}"
        );
    }
    let changed = |rev, edits: Vec<(u64, u64, &str)>| CollabEvent::Changed {
        path: PathBytes::from(FILE),
        rev,
        by: ana.me,
        changes: WireChange {
            edits: (edits.into_iter())
                .map(|(start, end, text)| (start, end, text.into()))
                .collect(),
        },
        check: None,
        more: 0,
    };
    assert_eq!(next(&mut bo.events), changed(1, vec![(0, 0, "pub ")]));
    assert_eq!(next(&mut bo.events), changed(2, vec![(16, 16, "\n")]));
    match next(&mut bo.events) {
        CollabEvent::Presence { peer, presence } => {
            assert_eq!((peer, presence.line, presence.rev), (ana.me, 2, 2));
        }
        ev => panic!("{ev:?}"),
    }
}

#[test]
fn open_uploads_text_in_chunks() {
    let config = Config::default();
    let (a, b) = (client(&config), client(&config));
    // 200 KiB of 7-byte lines, so the chunks' ends fall inside chars.
    let text = "é—x\n".repeat(29_257) + "x";
    assert_eq!(text.len(), 200 << 10);
    let (mut ana, mut bo) = (a.join("Ana").0, b.join("Bo").0);
    next(&mut ana.events);
    assert_eq!(a.open(ana.me, &text), Status::Ok);
    assert!(matches!(
        next(&mut ana.events),
        CollabEvent::Opened { len: None, .. }
    ));
    assert_eq!(b.open(bo.me, "mine\n"), Status::Ok);
    assert!(matches!(
        next(&mut bo.events),
        CollabEvent::Opened { rev: 0, len: Some(n), .. } if n == text.len() as u64
    ));
    let mut got = Vec::new();
    let mut chunks = 0;
    while got.len() < text.len() {
        match next(&mut bo.events) {
            CollabEvent::OpenedText(chunk) => {
                assert!(chunk.len() <= CHUNK, "{}", chunk.len());
                got.extend(chunk);
                chunks += 1;
            }
            ev => panic!("{ev:?}"),
        }
    }
    assert_eq!(got, text.as_bytes());
    assert_eq!(chunks, (text.len()).div_ceil(CHUNK));
}

#[test]
fn a_dropped_link_leaves_the_room() {
    let config = Config::default();
    let (a, b) = (client(&config), client(&config));
    let (ana, _) = a.join("Ana");
    let (mut bo, _) = b.join("Bo");
    a.cut.shutdown(Shutdown::Both).unwrap();
    assert_eq!(next(&mut bo.events), CollabEvent::PeerLeft(ana.me));
    // Who joins next finds only Bo.
    let (_, peers) = client(&config).join("Cy");
    assert_eq!(peers.iter().map(|p| p.id).collect::<Vec<_>>(), [bo.me]);
}

#[test]
fn ops_for_another_links_participant_are_refused() {
    let config = Config::default();
    let (a, b) = (client(&config), client(&config));
    let (_ana, mut bo) = pair(&a, &b, "one\n");
    let ana_me = _ana.me;
    for me in [ana_me, 9999] {
        assert!(refused(&b.open(me, "forged\n")), "open as {me}");
        assert!(
            refused(&b.push(me, 0, vec![(0, 0, "x".into())])),
            "push as {me}"
        );
        let presence = CollabOp::Presence {
            me,
            presence: presence(7),
        };
        assert!(refused(&b.op(&presence)), "presence as {me}");
        let close = CollabOp::Close {
            me,
            path: PathBytes::from(FILE),
        };
        assert!(refused(&b.op(&close)), "close as {me}");
    }
    // None of them reached the room: Ana's own presence is the next thing
    // Bo hears, and her file is still at revision 0.
    let presence = CollabOp::Presence {
        me: ana_me,
        presence: presence(3),
    };
    assert_eq!(a.op(&presence), Status::Ok);
    match next(&mut bo.events) {
        CollabEvent::Presence { peer, presence } => assert_eq!((peer, presence.line), (ana_me, 3)),
        ev => panic!("{ev:?}"),
    }
    assert_eq!(a.push(ana_me, 0, vec![(0, 0, "a".into())]), Status::Ok);
    assert!(matches!(
        next(&mut bo.events),
        CollabEvent::Changed { rev: 1, .. }
    ));
}

#[test]
fn a_link_that_stops_reading_is_ended_and_the_room_keeps_going() {
    let config = Config {
        rooms: Arc::new(fe_collab::LocalRooms::new().with_queue_limit(16 << 10)),
        ..Config::default()
    };
    // Ana's link takes the least it may unread, so she falls behind sooner.
    let a = connect(
        &config,
        fe_remote_proto::Config {
            window: MIN_WINDOW,
            ..common::client_config()
        },
    );
    let b = client(&config);
    let (mut ana, mut bo) = pair(&a, &b, "");
    // Ana reads nothing more while Bo types, 4 KiB at a time.
    let line = "x".repeat(4 << 10);
    let mut rev = 0;
    let left = loop {
        assert!(rev < 10_000, "Ana never fell behind");
        assert_eq!(b.push(bo.me, rev, vec![(0, 0, line.clone())]), Status::Ok);
        rev += 1;
        match next(&mut bo.events) {
            CollabEvent::Acked { rev: r, .. } => assert_eq!(r, rev),
            CollabEvent::PeerLeft(id) => break id,
            ev => panic!("{ev:?}"),
        }
    };
    assert_eq!(left, ana.me);
    // The room goes on without her.
    assert!(matches!(next(&mut bo.events), CollabEvent::Acked { .. }));
    assert_eq!(b.push(bo.me, rev, vec![(0, 0, "y".into())]), Status::Ok);
    assert!(matches!(
        next(&mut bo.events),
        CollabEvent::Acked { rev: r, .. } if r == rev + 1
    ));
    // Ana, reading again, gets what was on its way, then is ended.
    let mut changed = 0;
    loop {
        match next(&mut ana.events) {
            CollabEvent::Changed { by, .. } => {
                assert_eq!(by, bo.me);
                changed += 1;
            }
            CollabEvent::Ended(reason) => {
                assert_eq!(reason, EndReason::FellBehind);
                break;
            }
            ev => panic!("{ev:?}"),
        }
    }
    assert!(changed < rev, "{changed} of {rev}");
    assert_eq!(end(&mut ana.events), Status::Ok);
    assert!(refused(&a.push(ana.me, 0, vec![(0, 0, "z".into())])));
}

#[test]
fn ops_cancelled_behind_an_open_never_apply() {
    let config = Config::default();
    let (a, b) = (client(&config), client(&config));
    let (ana, mut bo) = pair(&a, &b, "one\n");
    // An open whose text is half in holds up the ops after it.
    let mut opening = a.start_open(ana.me, OTHER, 8);
    opening
        .send(&CollabEvent::OpenedText(b"two\n".to_vec()))
        .unwrap();
    let request = |op: &CollabOp| a.mux.request(chan::COLLAB, op).unwrap();
    let mut moved = request(&CollabOp::Presence {
        me: ana.me,
        presence: presence(7),
    });
    let mut pushed = request(&CollabOp::Push {
        me: ana.me,
        path: PathBytes::from(FILE),
        base: 0,
        changes: vec![WireChange {
            edits: vec![(0, 0, "x".into())],
        }],
        selection: None,
    });
    // A join sent after them is served at once: once it is in, so are
    // they, waiting their turn.
    let _cy = a.join("Cy");
    moved.cancel();
    pushed.cancel();
    opening
        .send(&CollabEvent::OpenedText(b"two\n".to_vec()))
        .unwrap();
    assert_eq!(end(&mut opening), Status::Ok);
    assert_eq!(end(&mut moved), Status::Cancelled);
    assert_eq!(end(&mut pushed), Status::Cancelled);
    // Neither reached the room: past Cy's arrival, Ana's next presence is
    // the next thing Bo hears, and her file is still at revision 0.
    let moved = CollabOp::Presence {
        me: ana.me,
        presence: presence(3),
    };
    assert_eq!(a.op(&moved), Status::Ok);
    assert!(matches!(next(&mut bo.events), CollabEvent::PeerJoined(_)));
    match next(&mut bo.events) {
        CollabEvent::Presence { peer, presence } => assert_eq!((peer, presence.line), (ana.me, 3)),
        ev => panic!("{ev:?}"),
    }
    assert_eq!(a.push(ana.me, 0, vec![(0, 0, "a".into())]), Status::Ok);
    assert!(matches!(
        next(&mut bo.events),
        CollabEvent::Changed { rev: 1, .. }
    ));
}

#[test]
fn a_refused_upload_never_holds_up_the_open_before_it() {
    // The daemon grants a channel the least credit it may.
    let mut config = Config::default();
    config.mux.window = MIN_WINDOW;
    let a = client(&config);
    let (ana, _) = a.join("Ana");
    let text = "x".repeat(2 * CHUNK);
    let mut first = a.start_open(ana.me, FILE, text.len());
    first
        .send(&CollabEvent::OpenedText(text.as_bytes()[..CHUNK].to_vec()))
        .unwrap();
    // A forged open behind it, whose text is more than all that credit.
    let window = MIN_WINDOW as usize;
    let mut forged = a.start_open(9999, OTHER, 2 * window);
    let status = within("the forged open", move || {
        for _ in 0..2 * window / CHUNK {
            if forged
                .send(&CollabEvent::OpenedText(vec![b'y'; CHUNK]))
                .is_err()
            {
                break;
            }
        }
        end(&mut forged)
    });
    assert!(refused(&status), "{status:?}");
    let status = within("the first open", move || {
        first
            .send(&CollabEvent::OpenedText(text.as_bytes()[CHUNK..].to_vec()))
            .unwrap();
        end(&mut first)
    });
    assert_eq!(status, Status::Ok);
}

#[test]
fn ops_over_the_limits_are_refused_and_the_room_keeps_going() {
    let config = Config::default();
    let (a, b) = (client(&config), client(&config));
    let (ana, mut bo) = pair(&a, &b, "one\n");
    let name = "n".repeat(MAX_NAME + 1);
    let op = CollabOp::Join {
        root: PathBytes::from(ROOT),
        name,
    };
    assert!(over_limits(&a.op(&op)), "a long name");
    let long = format!("{ROOT}/{}", "p".repeat(MAX_PATH));
    let mut opening = a.start_open(ana.me, &long, 0);
    assert!(over_limits(&end(&mut opening)), "a long path");
    let mut wide = presence(1);
    wide.selections = vec![(0, 0); MAX_SELECTIONS + 1];
    let op = CollabOp::Presence {
        me: ana.me,
        presence: wide,
    };
    assert!(over_limits(&a.op(&op)), "too many selections");
    // Bo heard none of it: Ana's next presence is the next thing he hears.
    let op = CollabOp::Presence {
        me: ana.me,
        presence: presence(2),
    };
    assert_eq!(a.op(&op), Status::Ok);
    match next(&mut bo.events) {
        CollabEvent::Presence { peer, presence } => assert_eq!((peer, presence.line), (ana.me, 2)),
        ev => panic!("{ev:?}"),
    }
}

#[test]
fn peers_too_many_for_one_frame_reach_a_joiner() {
    let config = Config::default();
    let a = client(&config);
    // Five, each as far into a file as the limits let it say.
    let mut presence = presence(1);
    presence.path = PathBytes::from(format!("/{}", "p".repeat(MAX_PATH - 1)).as_str());
    presence.selections = vec![(u32::MAX.into(), u32::MAX.into()); MAX_SELECTIONS];
    let mut five = Vec::new();
    for name in ["A", "B", "C", "D", "E"] {
        let (them, _) = a.join(name);
        let op = CollabOp::Presence {
            me: them.me,
            presence: presence.clone(),
        };
        assert_eq!(a.op(&op), Status::Ok);
        five.push(them);
    }
    let b = client(&config);
    let op = CollabOp::Join {
        root: PathBytes::from(ROOT),
        name: "Cy".into(),
    };
    let mut events = b.mux.request(chan::COLLAB, &op).unwrap();
    let (cy, mut peers) = match next(&mut events) {
        CollabEvent::Joined { me, peers, more } => {
            assert!(more > 0, "{} peers in one frame", peers.len());
            let mut all = peers;
            for _ in 0..more {
                match next(&mut events) {
                    CollabEvent::MorePeers(more) => all.extend(more),
                    ev => panic!("{ev:?}"),
                }
            }
            (me, all)
        }
        ev => panic!("{ev:?}"),
    };
    peers.sort_by_key(|peer| peer.id);
    let ids: Vec<u64> = five.iter().map(|them| them.me).collect();
    assert_eq!(peers.iter().map(|p| p.id).collect::<Vec<_>>(), ids);
    assert!(peers.iter().all(|p| p.presence.as_ref() == Some(&presence)));
    // Cy's stream goes on: what A does next reaches it.
    let op = CollabOp::Presence {
        me: five[0].me,
        presence: self::presence(4),
    };
    assert_eq!(a.op(&op), Status::Ok);
    match next(&mut events) {
        CollabEvent::Presence { peer, presence } => {
            assert_eq!((peer, presence.line), (five[0].me, 4));
        }
        ev => panic!("{ev:?}"),
    }
    assert_ne!(cy, five[0].me);
}

#[test]
fn a_change_too_big_for_one_frame_reaches_the_other() {
    let config = Config::default();
    let (a, b) = (client(&config), client(&config));
    let text = "x".repeat(36_000);
    let (mut ana, mut bo) = pair(&a, &b, &text);
    // Bo types 14,000 chars into the text Ana is about to delete, each
    // between two of hers.
    let typed = |from: u64| -> Vec<(u64, u64, String)> {
        (0..7_000)
            .map(|i| (from + 2 * i, from + 2 * i, "y".to_string()))
            .collect()
    };
    let mut bos = text.clone();
    for (base, edits) in [(0, typed(20_000)), (1, typed(3_000))] {
        bos = apply(&bos, &edits);
        assert_eq!(b.push(bo.me, base, edits), Status::Ok);
        assert!(matches!(next(&mut bo.events), CollabEvent::Acked { .. }));
    }
    // Ana, not having seen it, deletes it all: past Bo's typing, her
    // change is a deletion between each char of it.
    assert_eq!(
        a.push(ana.me, 0, vec![(0, 36_000, String::new())]),
        Status::Ok
    );
    let edits = match next(&mut bo.events) {
        CollabEvent::Changed {
            rev: 3,
            by,
            changes,
            more,
            ..
        } => {
            assert_eq!(by, ana.me);
            assert!(more > 0, "{} edits in one frame", changes.edits.len());
            let mut edits = changes.edits;
            for _ in 0..more {
                match next(&mut bo.events) {
                    CollabEvent::MoreEdits(more) => edits.extend(more.edits),
                    ev => panic!("{ev:?}"),
                }
            }
            edits
        }
        ev => panic!("{ev:?}"),
    };
    assert_eq!(apply(&bos, &edits), "y".repeat(14_000));
    // Both streams go on.
    for rev in [1, 2] {
        assert!(matches!(
            next(&mut ana.events),
            CollabEvent::Changed { rev: r, .. } if r == rev
        ));
    }
    assert!(matches!(
        next(&mut ana.events),
        CollabEvent::Acked { rev: 3, .. }
    ));
    assert_eq!(a.push(ana.me, 3, vec![(0, 0, "z".into())]), Status::Ok);
    assert!(matches!(
        next(&mut bo.events),
        CollabEvent::Changed {
            rev: 4,
            more: 0,
            ..
        }
    ));
}
