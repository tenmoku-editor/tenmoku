//! What a server says about its own health (`experimental/serverStatus`),
//! reported to the host once per change (T2110).

use std::sync::{Arc, Mutex, PoisonError};

use serde_json::json;

use super::{Clocked, answer};
use crate::fake::{Echo, Script};
use crate::router::{ServerStatusNotification, ServerStatusParams};
use crate::{LspEvent, ReadinessMode, ServerHealth, ServerSpec, ServerStatus};

/// A server whose readiness is its `experimental/serverStatus`, so one
/// notification can carry both its health and its readiness.
fn started() -> Clocked {
    Clocked::new(
        ServerSpec {
            readiness: ReadinessMode::ServerStatus,
            ..ServerSpec::new("fake", "fake-server")
        },
        Script::default(),
    )
}

/// Sends a status, and returns once the client has read it: the sink has
/// everything that status reports by then.
fn status(s: &Clocked, health: &str, quiescent: bool, message: Option<&str>) {
    s.fake
        .notify::<ServerStatusNotification>(ServerStatusParams {
            health: health.into(),
            quiescent,
            message: message.map(str::to_owned),
        });
    answer(s.manager.request::<Echo>(s.server, json!({}))).unwrap();
}

/// What the sink was told about a server, in the order it was told.
#[derive(Clone, Debug, PartialEq)]
enum Told {
    Health(ServerHealth, Option<String>),
    Status(ServerStatus),
}

/// Records [`Told`] from now on. `statuses` keeps the `Status` events too,
/// to pin their order against the health's.
fn watch(s: &Clocked, statuses: bool) -> Arc<Mutex<Vec<Told>>> {
    let told = Arc::new(Mutex::new(Vec::new()));
    let into = told.clone();
    s.events.probe(move |event| {
        let told = match event {
            LspEvent::Health {
                health, message, ..
            } => Some(Told::Health(*health, message.clone())),
            LspEvent::Status { status, .. } if statuses => Some(Told::Status(status.clone())),
            _ => None,
        };
        if let Some(told) = told {
            (into.lock().unwrap_or_else(PoisonError::into_inner)).push(told);
        }
    });
    told
}

fn told(seen: &Arc<Mutex<Vec<Told>>>) -> Vec<Told> {
    seen.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// A health, as the sink was told it.
fn health(health: ServerHealth, message: Option<&str>) -> Told {
    Told::Health(health, message.map(str::to_owned))
}

#[test]
fn health_changes_are_reported_once_each() {
    let s = started();
    let seen = watch(&s, false);
    const SCRIPTS: &str = "Failed to run build scripts";
    const METADATA: &str = "cargo metadata failed";

    // A session starts at Ok with nothing said, so an ok status reports no
    // change; the first non-ok one does.
    status(&s, "ok", true, None);
    status(&s, "warning", true, Some(SCRIPTS));
    // The same health and message again is not a change.
    status(&s, "warning", true, Some(SCRIPTS));
    status(&s, "ok", true, None);
    status(&s, "error", true, Some(METADATA));
    // A health this client doesn't know reads as Ok.
    status(&s, "sideways", true, None);

    assert_eq!(
        told(&seen),
        [
            health(ServerHealth::Warning, Some(SCRIPTS)),
            health(ServerHealth::Ok, None),
            health(ServerHealth::Error, Some(METADATA)),
            health(ServerHealth::Ok, None),
        ]
    );
}

#[test]
fn health_does_not_change_readiness() {
    let s = started();
    let seen = watch(&s, true);
    const SCRIPTS: &str = "Failed to run build scripts";

    // Quiescent with a warning is a ready server with something wrong,
    // and the health is reported before the readiness it comes with, so a
    // host can show it against a `Ready` server.
    status(&s, "warning", true, Some(SCRIPTS));
    s.expect(ServerStatus::Ready);
    assert_eq!(
        told(&seen),
        [
            health(ServerHealth::Warning, Some(SCRIPTS)),
            Told::Status(ServerStatus::Ready),
        ]
    );
}
