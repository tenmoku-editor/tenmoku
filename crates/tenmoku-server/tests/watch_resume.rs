//! A session's resumable watches (D § 3, § 7): while it's detached they keep
//! watching and record what changed, each path once, and past 10,000 paths a
//! single `Rescan`. The same watch asked for on the resumed session gets
//! that, and what was sent but never arrived. No test sleeps.

#![cfg(unix)]

mod common;

use common::{Host, claim_daemon, serve_client};
use fe_host::{Subscription, WatchHost};
use fe_remote_proto::{
    Event, FsChange, Mux, PathBytes, Resume, SessionToken, Status, Stream, WatchOp, chan,
};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use tenmoku_server::{Config, Daemon, Hosts};

/// The changes a watch may hold before they become a `Rescan`.
const PENDING_MOST: usize = 10_000;

/// A watch host the test feeds by hand, one watch after another.
#[derive(Default)]
struct FakeWatch {
    feeds: Mutex<Vec<Feed>>,
    /// Holds up the next watch before it starts: it says it has got there,
    /// then waits to be let on.
    gate: Mutex<Option<Gate>>,
}

type Gate = (mpsc::Sender<()>, Receiver<()>);

#[derive(Clone)]
struct Feed {
    changes: Arc<Mutex<Option<SyncSender<Vec<fe_host::FsChange>>>>>,
    stopped: Arc<Mutex<Receiver<()>>>,
}

/// Ends the feed when the subscription is dropped.
struct Source(Feed, mpsc::Sender<()>);

impl Drop for Source {
    fn drop(&mut self) {
        self.0.changes.lock().unwrap().take();
        let _ = self.1.send(());
    }
}

impl WatchHost for FakeWatch {
    fn watch(&self, _root: &Path) -> io::Result<Subscription<Vec<fe_host::FsChange>>> {
        let gate = self.gate.lock().unwrap().take();
        if let Some((there, on)) = gate {
            there.send(()).unwrap();
            let _ = on.recv();
        }
        let (tx, rx) = mpsc::sync_channel(0);
        let (stopped_tx, stopped_rx) = mpsc::channel();
        let feed = Feed {
            changes: Arc::new(Mutex::new(Some(tx))),
            stopped: Arc::new(Mutex::new(stopped_rx)),
        };
        self.feeds.lock().unwrap().push(feed.clone());
        Ok(Subscription::new(rx, Source(feed, stopped_tx)))
    }
}

impl FakeWatch {
    /// The only watch started.
    fn feed(&self) -> Feed {
        let feeds = self.feeds.lock().unwrap();
        assert_eq!(feeds.len(), 1, "watches started");
        feeds[0].clone()
    }

    /// Holds up the next watch: returns what says it's waiting, and what
    /// lets it on.
    fn hold_next(&self) -> (Receiver<()>, mpsc::Sender<()>) {
        let (there_tx, there) = mpsc::channel();
        let (on, on_rx) = mpsc::channel();
        *self.gate.lock().unwrap() = Some((there_tx, on_rx));
        (there, on)
    }
}

impl Feed {
    /// Hands `batch` to the server, and returns once it has been recorded.
    fn record(&self, batch: Vec<fe_host::FsChange>) {
        let tx = self
            .changes
            .lock()
            .unwrap()
            .clone()
            .expect("the watch is on");
        tx.send(batch).unwrap();
        // Taken only once the batch before is dealt with.
        tx.send(Vec::new()).unwrap();
    }

    fn on(&self) -> bool {
        self.changes.lock().unwrap().is_some()
    }

    fn wait_stopped(&self) {
        self.stopped.lock().unwrap().recv().unwrap();
    }
}

/// A daemon whose watches are the returned fake's.
fn daemon() -> (Host, Daemon, Arc<FakeWatch>) {
    let host = Host::new();
    let fake = Arc::new(FakeWatch::default());
    let watch = fake.clone();
    let config = Config {
        hosts: Arc::new(move || Hosts {
            watch: watch.clone(),
            ..Hosts::local()
        }),
        ..Config::default()
    };
    let (daemon, _) = claim_daemon(&host, config);
    (host, daemon, fake)
}

fn connect(daemon: &Daemon, resume: Option<SessionToken>) -> (Mux, SessionToken) {
    let resume = resume.map(|session| Resume {
        session,
        streams: Vec::new(),
    });
    let (mux, welcome, _) = serve_client(daemon, resume);
    (mux, welcome.session)
}

/// Drops `client`'s link, and waits for `session` to be detached.
fn hang_up(daemon: &Daemon, client: Mux, session: SessionToken) {
    drop(client);
    assert!(daemon.wait_for(|s| s.session(session).is_some_and(|s| !s.attached)));
}

/// The watch of key 7, past its first batch.
fn watch(client: &Mux, received: Option<u64>) -> Stream {
    let op = WatchOp::Resumable {
        root: PathBytes::from(Path::new("/project")),
        key: 7,
        received,
    };
    let mut stream = client.request(chan::WATCH, &op).unwrap();
    assert_eq!(batch(&mut stream), [], "the first batch says it's on");
    stream
}

fn batch(stream: &mut Stream) -> Vec<FsChange> {
    match stream.recv() {
        Some(Event::Data(bytes)) => stream.decode(&bytes).unwrap(),
        ev => panic!("{ev:?}"),
    }
}

/// The next `n` changes, however they're batched.
fn changes(stream: &mut Stream, n: usize) -> Vec<FsChange> {
    let mut got = Vec::new();
    while got.len() < n {
        got.extend(batch(stream));
    }
    got
}

fn host_path(name: &str) -> fe_host::FsChange {
    fe_host::FsChange::Path(PathBuf::from("/project").join(name))
}

fn wire_path(name: &str) -> FsChange {
    FsChange::Path(PathBytes::from(&*PathBuf::from("/project").join(name)))
}

/// A watch on a session that has since lost its link.
fn detached() -> (Host, Daemon, Arc<FakeWatch>, SessionToken) {
    let (host, daemon, fake) = daemon();
    let (client, session) = connect(&daemon, None);
    let stream = watch(&client, None);
    // The link goes first, so the request isn't cancelled.
    hang_up(&daemon, client, session);
    drop(stream);
    (host, daemon, fake, session)
}

#[test]
fn a_detached_sessions_watch_records_each_changed_path_once() {
    let (_host, daemon, fake, session) = detached();
    let feed = fake.feed();
    feed.record(vec![host_path("a"), host_path("b"), host_path("a")]);
    feed.record(vec![host_path("b"), host_path("c")]);

    let (client, resumed) = connect(&daemon, Some(session));
    assert_eq!(resumed, session);
    let mut stream = watch(&client, Some(0));
    assert_eq!(
        changes(&mut stream, 3),
        [wire_path("a"), wire_path("b"), wire_path("c")]
    );
    // The same watch goes on.
    fake.feed().record(vec![host_path("d")]);
    assert_eq!(batch(&mut stream), [wire_path("d")]);
}

#[test]
fn a_detached_watch_holds_pending_most_paths_and_past_them_one_rescan() {
    for over in [false, true] {
        let (_host, daemon, fake, session) = detached();
        let many = PENDING_MOST + usize::from(over);
        let paths = (0..many).map(|i| host_path(&i.to_string())).collect();
        fake.feed().record(paths);

        let (client, _) = connect(&daemon, Some(session));
        let mut stream = watch(&client, Some(0));
        if over {
            assert_eq!(batch(&mut stream), [FsChange::Rescan]);
            fake.feed().record(vec![host_path("after")]);
            assert_eq!(batch(&mut stream), [wire_path("after")]);
        } else {
            let got = changes(&mut stream, many);
            assert_eq!(got.len(), many);
            assert!(!got.contains(&FsChange::Rescan));
        }
    }
}

#[test]
fn what_was_sent_but_never_received_goes_again() {
    let (_host, daemon, fake) = daemon();
    let (client, session) = connect(&daemon, None);
    let mut stream = watch(&client, None);
    fake.feed().record(vec![host_path("a"), host_path("b")]);
    assert_eq!(changes(&mut stream, 2), [wire_path("a"), wire_path("b")]);
    hang_up(&daemon, client, session);
    fake.feed().record(vec![host_path("c")]);

    // The client got only the first of them.
    let (client, _) = connect(&daemon, Some(session));
    let mut stream = watch(&client, Some(1));
    assert_eq!(changes(&mut stream, 2), [wire_path("b"), wire_path("c")]);
}

#[test]
fn a_lost_links_late_request_leaves_the_resumed_watch_alone() {
    let (_host, daemon, fake) = daemon();
    let (client, session) = connect(&daemon, None);
    let (there, on) = fake.hold_next();
    let op = WatchOp::Resumable {
        root: PathBytes::from(Path::new("/project")),
        key: 7,
        received: None,
    };
    let late = client.request(chan::WATCH, &op).unwrap();
    there.recv().unwrap();
    hang_up(&daemon, client, session);
    drop(late);

    let (client, _) = connect(&daemon, Some(session));
    let stream = watch(&client, None);
    let kept = fake.feed();
    on.send(()).unwrap();
    // The late watch starts, and is stopped rather than kept.
    let late = loop {
        if let Some(feed) = fake.feeds.lock().unwrap().get(1) {
            break feed.clone();
        }
        std::thread::yield_now();
    };
    late.wait_stopped();

    hang_up(&daemon, client, session);
    drop(stream);
    kept.record(vec![host_path("a")]);
    let (client, _) = connect(&daemon, Some(session));
    let mut stream = watch(&client, Some(0));
    assert_eq!(batch(&mut stream), [wire_path("a")]);
}

#[test]
fn a_session_without_the_watch_answers_with_a_rescan() {
    let (_host, daemon, fake) = daemon();
    let (client, _) = connect(&daemon, None);
    let mut stream = watch(&client, Some(3));
    assert_eq!(batch(&mut stream), [FsChange::Rescan]);
    fake.feed().record(vec![host_path("a")]);
    assert_eq!(batch(&mut stream), [wire_path("a")]);
}

#[test]
fn a_cancelled_watch_stops_and_a_detached_one_doesnt() {
    let (_host, daemon, fake) = daemon();
    let (client, _) = connect(&daemon, None);
    let mut stream = watch(&client, None);
    stream.cancel();
    assert_eq!(stream.recv(), Some(Event::End(Status::Cancelled)));
    fake.feed().wait_stopped();

    let (_host, _daemon, fake, _) = detached();
    fake.feed().record(vec![host_path("a")]);
    assert!(fake.feed().on());
}
