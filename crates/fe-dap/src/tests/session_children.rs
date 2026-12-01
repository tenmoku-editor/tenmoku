// SPDX-License-Identifier: Apache-2.0

//! Child sessions (docs/decisions/r1b9dw3g0g-debugger.md §2 reverse
//! requests, card D23): the client says `supportsStartDebuggingRequest`,
//! an adapter's `startDebugging` reaches the host as
//! [`DapEvent::StartDebugging`] with the child's options, and the host's
//! [`ChildReply`] answers it.

use std::io;
use std::path::Path;
use std::sync::Arc;

use serde_json::json;

use super::session_harness::{
    Harness, options, options_with_breakpoint, start, start_beside, wait_client_response,
    wait_requests,
};
use crate::ChildReply;
use crate::fake::{CHILD_NAME, CHILD_TARGET, FakeLauncher, Script};
use crate::launcher::{AdapterIo, AdapterLauncher, AdapterTransport, LaunchCancel};
use crate::protocol::Message;
use crate::session::{DapEvent, SessionOptions, SessionState, StartRequest};

/// A parent whose adapter asks for a child once launched, the child's fake
/// stopping on entry.
fn parent_script() -> Script {
    Script {
        start_debugging: true,
        child: Some(Box::new(Script {
            stop_on_entry: true,
            ..Script::default()
        })),
        ..Script::default()
    }
}

/// Waits for `harness`'s `startDebugging`, and takes it out of its events.
fn child_request(harness: &mut Harness) -> (SessionOptions, ChildReply) {
    harness.wait("startDebugging", |events| {
        (events.iter()).any(|event| matches!(event, DapEvent::StartDebugging { .. }))
    });
    let at = (harness.events.iter())
        .position(|event| matches!(event, DapEvent::StartDebugging { .. }))
        .unwrap();
    match harness.events.remove(at) {
        DapEvent::StartDebugging { options, reply } => (*options, reply),
        _ => unreachable!(),
    }
}

#[test]
fn start_debugging_starts_a_child_session() {
    let mut parent = start(parent_script(), options_with_breakpoint());
    let fake = parent.fake(0);
    let initialize = wait_requests(&fake, "initialize", 1).remove(0);
    assert_eq!(
        initialize.arguments.unwrap()["supportsStartDebuggingRequest"],
        json!(true)
    );
    let (child, reply) = child_request(&mut parent);
    assert_eq!(child.request, StartRequest::Launch);
    assert_eq!(
        child.arguments,
        json!({ "name": CHILD_NAME, "__pendingTargetId": CHILD_TARGET })
            .as_object()
            .unwrap()
            .clone()
    );
    // The rest is the parent's: the same adapter, root and breakpoints.
    assert_eq!(child.adapter, options().adapter);
    assert_eq!(child.cwd, options().cwd);
    assert_eq!(child.breakpoints, options_with_breakpoint().breakpoints);

    // The host starts it on the parent's launcher, then answers.
    let mut child = start_beside(child, parent.launcher.clone(), parent.clock.clone());
    reply.started();
    let response = wait_client_response(&fake, "startDebugging");
    assert!(response.success, "{response:?}");

    // The child's adapter is launched with the child's configuration, and
    // the child session runs on its own: stopped on entry, while the
    // parent stops at its breakpoint.
    let child_fake = child.fake(1);
    let launch = wait_requests(&child_fake, "launch", 1).remove(0);
    assert_eq!(launch.arguments.unwrap()["__pendingTargetId"], CHILD_TARGET);
    child.wait_state(SessionState::Stopped);
    parent.wait_state(SessionState::Stopped);
    let entry = (child_fake.sent().into_iter()).find_map(|message| match message {
        Message::Event(event) if event.event == "stopped" => event.body,
        _ => None,
    });
    assert_eq!(entry.unwrap()["reason"], "entry");
    // The child asks for no child of its own.
    let child_asked = (child_fake.sent().into_iter())
        .any(|message| matches!(message, Message::Request(r) if r.command == "startDebugging"));
    assert!(!child_asked);

    // Stopping the child leaves the parent alone.
    child.session.stop();
    child.wait_ended();
    assert_eq!(parent.session.state(), SessionState::Stopped);
}

#[test]
fn a_child_that_fails_to_start_is_refused() {
    // The parent stops at a breakpoint and stays up: with none, its program
    // runs to its end, the session shuts down and the answer to the adapter,
    // which is going too, may never be written.
    let mut parent = start(parent_script(), options_with_breakpoint());
    let (_, reply) = child_request(&mut parent);
    reply.failed("no room");
    let response = wait_client_response(&parent.fake(0), "startDebugging");
    assert!(!response.success);
    assert_eq!(response.message.as_deref(), Some("no room"));
}

/// The fake, as if over TCP on port 4711.
struct OnPort(FakeLauncher);

impl AdapterLauncher for OnPort {
    fn launch(
        &self,
        spec: &crate::AdapterSpec,
        cwd: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<AdapterIo> {
        let mut io = self.0.launch(spec, cwd, cancel)?;
        io.port = Some(4711);
        Ok(io)
    }
}

#[test]
fn a_tcp_adapters_child_connects_to_its_port() {
    let mut options = options();
    options.adapter.transport = AdapterTransport::Tcp;
    let launcher = Arc::new(OnPort(FakeLauncher::new(parent_script())));
    let (sender, receiver) = std::sync::mpsc::channel();
    let clock = Arc::new(crate::ManualClock::new());
    let _session = crate::Session::start(options, launcher, clock, move |event| {
        let _ = sender.send(event);
    })
    .unwrap();
    let child = loop {
        match receiver.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(DapEvent::StartDebugging { options, .. }) => break options,
            Ok(_) => {}
            Err(err) => panic!("no startDebugging: {err}"),
        }
    };
    assert_eq!(child.adapter.transport, AdapterTransport::Port(4711));
}
