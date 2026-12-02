//! Streams the peer starts that this side hasn't claimed are held to a
//! count, and what came on them to a total: past either, the link is lost
//! (security review 2, R2).

use fe_remote_proto::testing::{self, RawPeer};
use fe_remote_proto::window::INITIAL_WINDOW;
use fe_remote_proto::{
    BUILD, CHUNK, Config, Event, IoError, IoKind, Kind, Link, Lost, Mux, Status, chan,
};
use std::thread;

const FIRST: u16 = chan::FIRST_DYNAMIC;
const CAP: u16 = Mux::UNCLAIMED_CAP as u16;

/// A client, and the raw server it handshook with.
fn raw_server() -> (Mux, RawPeer) {
    let (ours, theirs) = Link::pipe().unwrap();
    let raw = thread::spawn(move || {
        let mut raw = RawPeer::new(theirs);
        raw.welcome(BUILD, INITIAL_WINDOW);
        raw
    });
    let config = Config {
        heartbeat: None,
        ..Config::default()
    };
    let (client, _) = Mux::client(ours, config, testing::location(), None).unwrap();
    (client, raw.join().unwrap())
}

fn lost_over(mux: &Mux, what: &str) {
    match mux.wait_lost() {
        Lost::Protocol(why) => assert!(why.contains(what), "{why}"),
        lost => panic!("not a protocol error: {lost}"),
    }
}

#[test]
fn data_on_a_17th_unclaimed_channel_loses_the_link() {
    assert_eq!(CAP, 16);
    let (client, mut raw) = raw_server();
    for c in 0..CAP {
        raw.send_raw(Kind::Data, FIRST + c, 0, b"x");
    }
    raw.barrier(1);
    assert_eq!(client.lost(), None);
    // A claim makes room for another, and what came before it is there.
    let mut claimed = client.stream(FIRST).unwrap();
    assert_eq!(claimed.recv(), Some(Event::Data(b"x".to_vec())));
    raw.send_raw(Kind::Data, FIRST + CAP, 0, b"x");
    raw.barrier(2);
    assert_eq!(client.lost(), None);
    raw.send_raw(Kind::Data, FIRST + CAP + 1, 0, b"x");
    lost_over(&client, "past the 16 unclaimed streams allowed");
}

#[test]
fn an_end_or_a_cancel_alone_counts_as_an_unclaimed_stream() {
    let (client, mut raw) = raw_server();
    for c in 0..CAP {
        if c % 2 == 0 {
            raw.send(Kind::End, FIRST + c, 0, &Status::Ok);
        } else {
            raw.send(Kind::Cancel, FIRST + c, 0, &());
        }
    }
    raw.barrier(1);
    assert_eq!(client.lost(), None);
    raw.send(Kind::Cancel, FIRST + CAP, 0, &());
    lost_over(&client, "unclaimed streams allowed");
}

#[test]
fn bytes_held_on_unclaimed_streams_past_8_mib_lose_the_link() {
    assert_eq!(Mux::UNCLAIMED_BYTES, 8 << 20);
    let (client, mut raw) = raw_server();
    let chunk = vec![7; CHUNK];
    let per_chan = INITIAL_WINDOW as usize / CHUNK;
    // Each channel keeps within its own window.
    let fits = Mux::UNCLAIMED_BYTES / (CHUNK + size_of::<Event>());
    for n in 0..fits {
        raw.send_raw(Kind::Data, FIRST + (n / per_chan) as u16, 0, &chunk);
    }
    raw.barrier(1);
    assert_eq!(client.lost(), None);
    // What a claimed stream holds isn't counted.
    let _claimed = client.stream(FIRST).unwrap();
    for _ in 0..per_chan {
        raw.send_raw(Kind::Data, FIRST + 10, 0, &chunk);
    }
    raw.barrier(2);
    assert_eq!(client.lost(), None);
    raw.send_raw(Kind::Data, FIRST + 11, 0, &chunk);
    lost_over(&client, "bytes held on unclaimed streams");
}

#[test]
fn an_events_own_cost_counts_so_tiny_bodies_cant_pass_the_cap() {
    let (client, mut raw) = raw_server();
    // Far under 8 MiB of bodies, and under each channel's window.
    let fits = Mux::UNCLAIMED_BYTES / (1 + size_of::<Event>());
    for n in 0..fits {
        raw.send_raw(Kind::Data, FIRST + (n % 4) as u16, 0, b"x");
    }
    raw.barrier(1);
    assert_eq!(client.lost(), None);
    raw.send_raw(Kind::Data, FIRST, 0, b"x");
    lost_over(&client, "bytes held on unclaimed streams");
}

#[test]
fn an_ends_message_counts_towards_the_bytes() {
    let (client, mut raw) = raw_server();
    // An `End` costs no credit, and its message may be most of a frame.
    let end = Status::Error(IoError {
        kind: IoKind::Other,
        message: "m".repeat(900 << 10),
    });
    let fits = Mux::UNCLAIMED_BYTES / (900 << 10);
    for c in 0..fits as u16 {
        raw.send(Kind::End, FIRST + c, 0, &end);
    }
    raw.barrier(1);
    assert_eq!(client.lost(), None);
    raw.send(Kind::End, FIRST + CAP - 1, 0, &end);
    lost_over(&client, "bytes held on unclaimed streams");
}
