// SPDX-License-Identifier: Apache-2.0

//! The configuration-complete marker: told once `configurationDone` is
//! answered, not by a stop that comes before. The event is matched by its
//! `Debug` name, so this builds, and fails, without the marker.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use fe_dap::fake::{FakeLauncher, Fault, FaultKind, Script, THREAD_ID, Trigger};
use fe_dap::protocol::{EventMessage, StoppedBody, event};
use fe_dap::{AdapterSpec, DapEvent, ManualClock, Message, Session, SessionOptions};

/// The events up to the first `last` accepts, each as its `Debug` text.
fn until(events: &Receiver<DapEvent>, last: impl Fn(&str) -> bool) -> Vec<String> {
    let mut seen = Vec::new();
    loop {
        let event = events
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|err| panic!("{err}; saw {seen:#?}"));
        let event = format!("{event:?}");
        let done = last(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

#[test]
fn the_configured_marker_follows_configuration_done_not_an_early_stop() {
    // On entry the held reply leaves the program stopped, not run to its
    // end, so it has a thread for the early stop.
    let script = Script {
        stop_on_entry: true,
        faults: vec![Fault::new(
            "configurationDone",
            FaultKind::ReplyAfter(Trigger::Manual),
        )],
        ..Default::default()
    };
    let launcher = Arc::new(FakeLauncher::new(script));
    let (sender, events) = channel();
    let options = SessionOptions {
        adapter: AdapterSpec::new("fake", "fake"),
        cwd: "/fake".into(),
        ..Default::default()
    };
    // The clock stands still: no timeout or grace completes anything.
    let clock = Arc::new(ManualClock::new());
    let session = Session::start(options, launcher.clone(), clock, move |event| {
        let _ = sender.send(event);
    })
    .expect("the session thread starts");
    let fake = launcher.wait_for_launch(0);
    fake.wait_until("configurationDone", |received, _| {
        received.iter().any(
            |message| matches!(message, Message::Request(r) if r.command == "configurationDone"),
        )
    });
    let stopped = StoppedBody {
        reason: "entry".into(),
        thread_id: Some(THREAD_ID),
        ..Default::default()
    };
    let stopped = EventMessage::new::<event::Stopped>(0, &stopped);
    fake.send(Message::Event(stopped));

    // The stop fetches `threads` itself. Its reply is taken here: released
    // first, `configurationDone` could be answered after it, and it would
    // read as the baseline below.
    let before = until(&events, |event| event.starts_with("Threads("));
    assert!(
        !before.iter().any(|event| event == "Configured"),
        "configurationDone is unanswered: {before:#?}"
    );

    fake.release();
    // The thread baseline follows configuration and the launch response.
    let after = until(&events, |event| {
        event == "Configured" || event.starts_with("Threads(")
    });
    assert_eq!(
        after.last().map(String::as_str),
        Some("Configured"),
        "{after:#?}"
    );
    drop(session);
}
