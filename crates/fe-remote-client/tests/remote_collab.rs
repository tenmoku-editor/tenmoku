//! `RemoteHost` as fe-collab's `RoomHost` (live pairing § 2.2): two hosts,
//! each over its own injected-latency `Delayed` link to a tenmoku-server
//! session in this process, the sessions sharing one `Config` and so one
//! set of rooms.

#![cfg(unix)]

use fe_collab::{
    ChangeSet, EndReason, LocalRooms, PeerId, Presence, Replica, RoomEvent, RoomHost, RoomSession,
};
use fe_remote_client::{Conn, Connection, LinkError, RemoteHost};
use fe_remote_proto::testing::{self, Latency, accept_any, delayed};
use fe_remote_proto::{CollabEvent, Config as MuxConfig, Link, Location, Mux, PathBytes, Stream};
use fe_text::Text;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;
use tenmoku_server::Config;

const ONE_WAY: Duration = Duration::from_millis(2);

/// How long a test waits for an event, on a loaded machine. Never a sleep:
/// the wait ends when the event comes.
const WAIT: Duration = Duration::from_secs(30);

/// A session served in this process by `config`, its client's link delayed
/// by [`ONE_WAY`] each way; shutting the socket down drops the link.
fn serve(config: &Config) -> (Connection, UnixStream) {
    let (client, server) = UnixStream::pair().unwrap();
    let config = config.clone();
    let server = tenmoku_server::socket_link(server).unwrap();
    thread::spawn(move || tenmoku_server::serve(server, config));
    let cut = client.try_clone().unwrap();
    let link = delayed(
        tenmoku_server::socket_link(client).unwrap(),
        Latency::one_way(ONE_WAY),
    );
    let config = MuxConfig {
        heartbeat: None,
        ..MuxConfig::default()
    };
    let location = Location {
        destination: "test".into(),
        path: PathBytes(b"/".to_vec()),
    };
    let (mux, welcome) = Mux::client(link, config, location, None).unwrap();
    (Connection::over(mux, welcome), cut)
}

fn next(session: &RoomSession) -> RoomEvent {
    session.events.recv_timeout(WAIT).expect("no event came")
}

/// The pairing room's folder. Nothing is read from it.
fn root() -> &'static Path {
    Path::new("/root")
}

fn file() -> PathBuf {
    root().join("a.txt")
}

fn join(host: &RemoteHost, name: &str) -> RoomSession {
    host.join(root(), name).unwrap()
}

/// Two participants, `a` then `b`, each over its own link, past the events
/// of their joining.
fn pair() -> (RoomSession, RoomSession) {
    let config = Config::default();
    let a = join(&RemoteHost::new(Conn::new(serve(&config).0)), "a");
    assert!(matches!(next(&a), RoomEvent::Joined { peers } if peers.is_empty()));
    let b = join(&RemoteHost::new(Conn::new(serve(&config).0)), "b");
    assert!(matches!(next(&b), RoomEvent::Joined { peers } if peers[0].id == a.me));
    assert!(matches!(next(&a), RoomEvent::PeerJoined(peer) if peer.id == b.me));
    (a, b)
}

/// The room's text, as `session` is given it on opening [`file`] with `own`.
fn open(session: &RoomSession, own: &str) -> Option<String> {
    session.ops.open(&file(), &Text::new(own), None).unwrap();
    match next(session) {
        RoomEvent::Opened { rev: 0, text, .. } => text.map(|text| text.to_string()),
        other => panic!("not opened: {other:?}"),
    }
}

fn insert(text: &str) -> ChangeSet {
    ChangeSet::new(vec![(0..0, text.into())])
}

/// Types `typed` at the start of `session`'s copy and pushes it.
fn push(session: &RoomSession, replica: &mut Replica, text: &mut Text, typed: &str) {
    let change = insert(typed);
    *text = change.apply(text);
    let send = replica.local(change).unwrap();
    (session.ops)
        .push(&file(), send.base, send.changes, None)
        .unwrap();
}

/// Takes events until `session` has its own push acknowledged and the
/// other's change applied.
fn settle(session: &RoomSession, replica: &mut Replica, text: &mut Text) {
    let (mut acked, mut changed) = (false, false);
    while !(acked && changed) {
        match next(session) {
            RoomEvent::Acked { rev, .. } => {
                assert!(replica.ack(rev).is_none());
                acked = true;
            }
            RoomEvent::Changed { rev, changes, .. } => {
                *text = replica.remote(rev, &changes).apply(text);
                changed = true;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn two_remote_hosts_edit_one_document() {
    let (a, b) = pair();
    assert_eq!(open(&a, "shared\n"), None);
    assert_eq!(open(&b, "b's own\n").as_deref(), Some("shared\n"));
    let (mut a_text, mut b_text) = (Text::new("shared\n"), Text::new("shared\n"));
    let (mut a_replica, mut b_replica) = (Replica::new(0), Replica::new(0));
    push(&a, &mut a_replica, &mut a_text, "A");
    push(&b, &mut b_replica, &mut b_text, "B");
    settle(&a, &mut a_replica, &mut a_text);
    settle(&b, &mut b_replica, &mut b_text);
    assert_eq!(a_text.to_string(), b_text.to_string());
    assert_eq!(a_text.len(), "ABshared\n".len());
}

#[test]
fn an_open_over_a_chunk_arrives_whole() {
    let (a, b) = pair();
    // 300 KiB, of a three-byte char, so chunks cut inside one.
    let text = "€".repeat(100 << 10);
    assert!(text.len() > fe_remote_proto::CHUNK);
    assert_eq!(open(&a, &text), None);
    assert!(open(&b, "") == Some(text), "the text differs");
}

#[test]
fn presence_reaches_the_other_participant() {
    let (a, b) = pair();
    let presence = Presence {
        path: file(),
        rev: 0,
        selections: vec![(3, 5), (9, 9)],
        line: 2,
        top_line: 1.5,
        active: true,
    };
    a.ops.presence(presence.clone()).unwrap();
    match next(&b) {
        RoomEvent::Presence {
            peer,
            presence: got,
        } => assert_eq!((peer, got), (a.me, presence)),
        other => panic!("unexpected {other:?}"),
    }
}

fn assert_left(session: &RoomSession, who: PeerId) {
    match next(session) {
        RoomEvent::PeerLeft(id) => assert_eq!(id, who),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn a_cut_link_ends_and_rejoins_on_the_next_connection() {
    let config = Config::default();
    let (connection, cut) = serve(&config);
    let conn = Conn::new(connection);
    let a = join(&RemoteHost::new(conn.clone()), "a");
    assert!(matches!(next(&a), RoomEvent::Joined { .. }));
    let b = join(&RemoteHost::new(Conn::new(serve(&config).0)), "b");
    assert!(matches!(next(&b), RoomEvent::Joined { .. }));
    assert!(matches!(next(&a), RoomEvent::PeerJoined(_)));

    let first = conn.current().unwrap();
    cut.shutdown(std::net::Shutdown::Both).unwrap();
    first.mux().wait_lost();
    assert!(matches!(next(&a), RoomEvent::Ended(EndReason::Lost)));
    assert_left(&b, a.me);
    let lost = a.ops.close(&file()).unwrap_err();
    assert!(
        matches!(LinkError::of(&lost), Some(LinkError::Lost(_))),
        "{lost}"
    );

    conn.reconnected(serve(&config).0);
    let me = match next(&a) {
        RoomEvent::Rejoined { me, peers } => {
            assert_eq!(peers.iter().map(|p| p.id).collect::<Vec<_>>(), [b.me]);
            me
        }
        other => panic!("unexpected {other:?}"),
    };
    assert_ne!(me, a.me);
    assert!(matches!(next(&b), RoomEvent::PeerJoined(peer) if peer.id == me));
    // Ops are the new participant's.
    assert_eq!(open(&a, "back\n"), None);
}

#[test]
fn dropping_the_session_cancels_the_join() {
    let (a, b) = pair();
    let left = a.me;
    drop(a);
    // The link stays up: it is the cancel that leaves.
    assert_left(&b, left);
}

#[test]
fn a_participant_that_stops_reading_falls_behind() {
    // Each change the room passes on: the most one `Changed` inserts.
    let chunk = "x".repeat(fe_collab::MAX_CHUNK);
    let config = Config {
        rooms: Arc::new(LocalRooms::new().with_queue_limit(4 * chunk.len())),
        ..Config::default()
    };
    let a = join(&RemoteHost::new(Conn::new(serve(&config).0)), "a");
    assert!(matches!(next(&a), RoomEvent::Joined { .. }));
    let b = join(&RemoteHost::new(Conn::new(serve(&config).0)), "b");
    assert!(matches!(next(&b), RoomEvent::Joined { .. }));
    assert!(matches!(next(&a), RoomEvent::PeerJoined(_)));
    assert_eq!(open(&a, &chunk), None);
    assert!(open(&b, "").is_some());

    // `a` reads nothing while `b` rewrites the document, until the room
    // gives up on `a`: far less than this many rewrites.
    let rewrite = ChangeSet::new(vec![(0..chunk.len(), chunk.as_str().into())]);
    let fell = (0..400).any(|rev| {
        (b.ops)
            .push(&file(), rev, vec![rewrite.clone()], None)
            .unwrap();
        match next(&b) {
            RoomEvent::Acked { .. } => false,
            RoomEvent::PeerLeft(id) => id == a.me,
            other => panic!("unexpected {other:?}"),
        }
    });
    assert!(fell, "the participant that reads nothing stays in the room");

    let ended = loop {
        match next(&a) {
            RoomEvent::Changed { .. } => {}
            RoomEvent::Ended(reason) => break reason,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert_eq!(ended, EndReason::FellBehind);
    let after = a.events.recv_timeout(WAIT).map(drop);
    assert_eq!(after, Err(RecvTimeoutError::Disconnected));
}

/// A connection to a server of the test's own: each join's stream, as it
/// arrives, comes on the receiver.
fn scripted() -> (Connection, Receiver<Stream>) {
    let (ours, theirs) = Link::pipe().unwrap();
    let config = MuxConfig {
        heartbeat: None,
        ..MuxConfig::default()
    };
    let server = config.clone();
    let (joins, arrived) = mpsc::channel();
    thread::spawn(move || {
        let (mux, _) = Mux::server(theirs, server, accept_any).unwrap();
        while let Some(incoming) = mux.accept() {
            if joins.send(incoming.stream).is_err() {
                return;
            }
        }
    });
    let (mux, welcome) = Mux::client(ours, config, testing::location(), None).unwrap();
    (Connection::over(mux, welcome), arrived)
}

/// A session joined to a scripted server, with the server's end of it.
fn scripted_session(conn: &Conn, joins: Receiver<Stream>) -> (RoomSession, Stream) {
    let host = RemoteHost::new(conn.clone());
    let joining = thread::spawn(move || join(&host, "a"));
    let server = joins.recv_timeout(WAIT).unwrap();
    server
        .send(&CollabEvent::Joined {
            me: 1,
            peers: Vec::new(),
            more: 0,
        })
        .unwrap();
    let session = joining.join().unwrap();
    assert!(matches!(next(&session), RoomEvent::Joined { .. }));
    (session, server)
}

/// Waits for the client to cancel the request `server` answers.
fn cancelled(mut server: Stream) {
    let (done, seen) = mpsc::channel();
    thread::spawn(move || {
        while server.recv().is_some() {}
        let _ = done.send(());
    });
    seen.recv_timeout(WAIT)
        .expect("the request is not cancelled");
}

#[test]
fn an_ended_session_cancels_the_join_and_does_not_rejoin() {
    let (connection, joins) = scripted();
    let conn = Conn::new(connection);
    let (session, server) = scripted_session(&conn, joins);
    server
        .send(&CollabEvent::Ended(fe_remote_proto::EndReason::Closed))
        .unwrap();
    // The server leaves the stream open: the client drops it.
    assert!(matches!(
        next(&session),
        RoomEvent::Ended(EndReason::Closed)
    ));
    cancelled(server);
    let after = session.events.recv_timeout(WAIT).map(drop);
    assert_eq!(after, Err(RecvTimeoutError::Disconnected));
}

#[test]
fn dropping_the_session_while_it_rejoins_cancels_the_join() {
    let (connection, joins) = scripted();
    let conn = Conn::new(connection);
    let (session, _server) = scripted_session(&conn, joins);
    let first = conn.current().unwrap();
    conn.shutdown();
    first.mux().wait_lost();
    assert!(matches!(next(&session), RoomEvent::Ended(EndReason::Lost)));
    let (connection, joins) = scripted();
    conn.reconnected(connection);
    // The join is left unanswered.
    let server = joins.recv_timeout(WAIT).unwrap();
    drop(session);
    cancelled(server);
}
