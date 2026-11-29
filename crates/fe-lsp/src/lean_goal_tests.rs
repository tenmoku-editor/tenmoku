//! `$/lean/plainGoal`, then `$/lean/plainTermGoal`, over the fake server.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fe_buffer::Buffer;
use futures::FutureExt;
use lsp_types::{NumberOrString, Position, PositionEncodingKind, Url};
use serde_json::{Value, json};

use super::{PLAIN_GOAL, PLAIN_TERM_GOAL};
use crate::fake::{
    FAKE_ROOT, FakeServer, InitializeReply, Record, Reply, Script, Scripted, fake_path,
    initialize_result,
};
use crate::{Clock, LeanGoal, LspError, LspManager, ManualClock, ServerId, SystemClock, TermGoal};

const TEXT: &str = "theorem t : ∀ n : ℕ, n = n := by\n  rfl\n";

/// A manager on a fake server that negotiated `encoding` and answers
/// `replies`. The manager's clock never moves, so no backstop drains.
fn started(
    encoding: PositionEncodingKind,
    replies: &[(&str, Reply)],
) -> (FakeServer, LspManager, ServerId) {
    let fake = FakeServer::new(Script {
        initialize: InitializeReply::Result(Box::new(initialize_result(Some(encoding)))),
        replies: (replies.iter())
            .map(|(method, reply)| ((*method).to_owned(), Scripted::now(reply.clone())))
            .collect::<HashMap<_, _>>(),
        ..Script::default()
    });
    let mut manager = LspManager::with_clock(fake.launcher(), Arc::new(ManualClock::new()), |_| {});
    let server = manager
        .start(crate::ServerSpec::new("lean", "lake"), Path::new(FAKE_ROOT))
        .unwrap();
    fake.wait_initialized();
    (fake, manager, server)
}

/// Opens `buffer` on `server` as `name`, in `language`, and waits for its
/// `didOpen`.
fn open(
    fake: &FakeServer,
    manager: &mut LspManager,
    server: ServerId,
    buffer: &mut Buffer,
    name: &str,
    language: &str,
) -> Url {
    let path = fake_path(name);
    let subscription = buffer.subscribe();
    (manager.open_on(
        server,
        buffer.id(),
        buffer.text().clone(),
        buffer.version(),
        subscription,
        &path,
        language,
    ))
    .unwrap();
    let uri = Url::from_file_path(&path).unwrap();
    fake.wait_for_document(&uri, "didOpen", |r| r.is_some_and(|r| r.open));
    uri
}

/// Waits for `reply`; panics after 10 s of real time.
fn answer<T>(reply: impl Future<Output = T>) -> T {
    let wait = Duration::from_secs(10);
    let reply = reply.fuse();
    let timeout = SystemClock.sleep(wait).fuse();
    futures::pin_mut!(reply, timeout);
    async_io::block_on(async {
        futures::select_biased! {
            answer = reply => answer,
            () = timeout => panic!("no answer in {wait:?}"),
        }
    })
}

/// The `method` requests the fake got: each one's id and params.
fn asked(fake: &FakeServer, method: &str) -> Vec<(NumberOrString, Value)> {
    (fake.records().into_iter())
        .filter_map(|record| match record {
            Record::Request {
                id,
                method: m,
                params,
            } if m == method => Some((id, params)),
            _ => None,
        })
        .collect()
}

/// The LSP position of byte `offset` of `text`, counted as the protocol
/// says, not with fe-lsp's converter.
fn position(text: &str, offset: usize, utf16: bool) -> Value {
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let column = &before[before.rfind('\n').map_or(0, |at| at + 1)..];
    let character = if utf16 {
        column.encode_utf16().count()
    } else {
        column.len()
    };
    serde_json::to_value(Position::new(line as u32, character as u32)).unwrap()
}

fn plain_goal(goals: &[&str]) -> Reply {
    Reply::Result(json!({ "rendered": goals.join("\n"), "goals": goals }))
}

#[test]
fn plain_goal_is_asked_at_the_utf16_position() {
    let offset = TEXT.find("ℕ, ").unwrap() + "ℕ, ".len();
    let goals = ["n : ℕ\n⊢ n = n"];
    for (encoding, utf16) in [
        (PositionEncodingKind::UTF16, true),
        (PositionEncodingKind::UTF8, false),
    ] {
        let (fake, mut manager, server) = started(encoding, &[(PLAIN_GOAL, plain_goal(&goals))]);
        let mut buffer = Buffer::new(TEXT);
        let uri = open(&fake, &mut manager, server, &mut buffer, "T.lean", "lean");
        let goal = answer(manager.lean_goal(buffer.id(), buffer.version(), offset));
        assert_eq!(
            goal,
            Ok(Some(LeanGoal::new(vec![goals[0].to_owned()], None)))
        );
        let asks = asked(&fake, PLAIN_GOAL);
        assert_eq!(asks.len(), 1, "one plainGoal");
        let (_, params) = &asks[0];
        assert_eq!(params["textDocument"]["uri"], json!(uri));
        assert_eq!(params["position"], position(TEXT, offset, utf16));
        // A non-null goal asks nothing more.
        assert!(asked(&fake, PLAIN_TERM_GOAL).is_empty());
    }
    // The two encodings count differently on this line.
    let offset = TEXT.find("ℕ, ").unwrap() + "ℕ, ".len();
    assert_ne!(position(TEXT, offset, true), position(TEXT, offset, false));
}

#[test]
fn a_null_goal_asks_the_term_goal_and_decodes_its_range() {
    // `ℕ` after `∀ n : `: three bytes each for `∀` and `ℕ`, one UTF-16
    // unit each.
    let start = TEXT.find("ℕ").unwrap();
    let end = start + "ℕ".len();
    let range = json!({
        "start": position(TEXT, start, true),
        "end": position(TEXT, end, true),
    });
    let (fake, mut manager, server) = started(
        PositionEncodingKind::UTF16,
        &[
            (PLAIN_GOAL, Reply::Result(Value::Null)),
            (
                PLAIN_TERM_GOAL,
                Reply::Result(json!({ "goal": "Type", "range": range })),
            ),
        ],
    );
    let mut buffer = Buffer::new(TEXT);
    open(&fake, &mut manager, server, &mut buffer, "T.lean", "lean");
    let goal = answer(manager.lean_goal(buffer.id(), buffer.version(), start + 1));
    assert_eq!(
        goal,
        Ok(Some(LeanGoal::new(
            Vec::new(),
            Some(TermGoal::new("Type", start..end))
        )))
    );
    // At the same position as the goal it followed.
    let (_, goal_params) = asked(&fake, PLAIN_GOAL).pop().unwrap();
    let (_, term_params) = asked(&fake, PLAIN_TERM_GOAL).pop().unwrap();
    assert_eq!(goal_params, term_params);

    // Both null: no goal.
    fake.set_reply(PLAIN_TERM_GOAL, Scripted::now(Reply::Result(Value::Null)));
    let goal = answer(manager.lean_goal(buffer.id(), buffer.version(), start));
    assert_eq!(goal, Ok(None));

    // A reply of neither shape is an error, not a panic.
    fake.set_reply(
        PLAIN_TERM_GOAL,
        Scripted::now(Reply::Result(json!({ "goal": 3 }))),
    );
    let goal = answer(manager.lean_goal(buffer.id(), buffer.version(), start));
    assert!(matches!(goal, Err(LspError::Protocol(_))), "{goal:?}");
}

#[test]
fn no_lean_session_is_server_down() {
    let (fake, mut manager, server) = started(
        PositionEncodingKind::UTF16,
        &[(PLAIN_GOAL, plain_goal(&["⊢ True"]))],
    );
    // A buffer of another language, on the same session.
    let mut rust = Buffer::new("fn main() {}\n");
    open(&fake, &mut manager, server, &mut rust, "main.rs", "rust");
    let goal = answer(manager.lean_goal(rust.id(), rust.version(), 3));
    assert_eq!(goal, Err(LspError::ServerDown));

    // A `lean` buffer whose server can't start (the root isn't trusted):
    // it waits, with no session.
    manager.set_trust(|_| false);
    let mut lean = Buffer::new(TEXT);
    let path = fake_path("T.lean");
    (manager.open(
        Some(Path::new(FAKE_ROOT)),
        lean.id(),
        lean.text().clone(),
        lean.version(),
        lean.subscribe(),
        &path,
        "lean",
    ))
    .unwrap();
    let before = manager.running_servers().len();
    let goal = answer(manager.lean_goal(lean.id(), lean.version(), 3));
    assert_eq!(goal, Err(LspError::ServerDown));
    // Nothing started, nothing asked.
    assert_eq!(manager.running_servers().len(), before);
    assert!(asked(&fake, PLAIN_GOAL).is_empty());
    assert_eq!(fake.launches(), 1);
}

#[test]
fn dropping_the_future_cancels_the_request() {
    let (fake, mut manager, server) =
        started(PositionEncodingKind::UTF16, &[(PLAIN_GOAL, Reply::Never)]);
    let mut buffer = Buffer::new(TEXT);
    open(&fake, &mut manager, server, &mut buffer, "T.lean", "lean");
    let mut goal = Box::pin(manager.lean_goal(buffer.id(), buffer.version(), 0));
    assert!((&mut goal).now_or_never().is_none());
    let records = fake.wait_for("the plainGoal", |records| {
        records
            .iter()
            .any(|record| matches!(record, Record::Request { method, .. } if method == PLAIN_GOAL))
    });
    let id = (records.into_iter())
        .find_map(|record| match record {
            Record::Request { id, method, .. } if method == PLAIN_GOAL => Some(id),
            _ => None,
        })
        .unwrap();
    drop(goal);
    fake.wait_for("$/cancelRequest", |records| {
        records.iter().any(|record| {
            matches!(record, Record::Notification { method, params }
                if method == "$/cancelRequest" && params["id"] == json!(id))
        })
    });
}
