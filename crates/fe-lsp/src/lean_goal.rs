//! Lean 4's goal at a position (`$/lean/plainGoal`, else
//! `$/lean/plainTermGoal`): the plain-text part of VS Code's infoview,
//! which no LSP request has an equivalent of. The infoview's RPC widgets
//! (`$/lean/rpc/*`) are left out.
//!
//! - **Which session.** The buffer's lead, and only while the buffer is
//!   synced as `lean`. Otherwise, or with no session, the answer is
//!   [`LspError::ServerDown`], and nothing is sent or started.
//! - **Where.** Admitted at the version the caller names, as
//!   [`hover`](LspManager::hover) is for one server: `offset` is a byte
//!   offset of that version, sent in the session's position encoding.
//!   A server that has moved on answers `Unavailable("buffer changed")`:
//!   nothing is rebased.
//! - **Which run.** [`LspManager::lean_session`] names what would answer:
//!   the lead and its open of the buffer. It changes as the server is
//!   turned off or on, restarts, or opens the buffer, so a caller showing
//!   an answer knows to ask again.
//! - **Which goal.** `$/lean/plainGoal` first: the tactic goals there.
//!   Only if that's `null` (no tactic proof at the position),
//!   `$/lean/plainTermGoal` at the same position and version: the expected
//!   type of the term there, its range in bytes of that version. Both
//!   `null` is no goal. Each request is issued by the server's actor, as
//!   every request is, so its id is the one cancellation names.
//! - **How long.** Both wait until Lean has elaborated up to the position,
//!   seconds on a first open, so fe-lsp sets no deadline of its own: the
//!   caller drops the future to give up, which cancels whichever request
//!   is out with `$/cancelRequest` by its wire id (as custom.rs does).
//! - **Failures.** A reply that doesn't read as either shape is
//!   [`LspError::Protocol`], logged.

use std::ops::Range;

use fe_buffer::{BufferId, Version};
use futures::FutureExt;
use futures::channel::{mpsc, oneshot};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::document::Admitted;
use crate::event::{LspError, ServerId};
use crate::identity::{IncarnationId, SessionId};
use crate::manager::LspManager;
use crate::requests::call_raw;
use crate::server::{Admit, Command};

/// The tactic goals at a position.
pub const PLAIN_GOAL: &str = "$/lean/plainGoal";

/// The expected type of the term at a position.
pub const PLAIN_TERM_GOAL: &str = "$/lean/plainTermGoal";

/// The LSP language id Lean documents are synced as.
const LEAN: &str = "lean";

/// What Lean says is to be proved at a position.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LeanGoal {
    /// The tactic goals, each pretty-printed as Lean sent it. Empty when
    /// there's a tactic proof at the position with no goals left, and
    /// when `term` answers instead.
    pub goals: Vec<String>,
    /// The term goal, given only when there's no tactic proof at the
    /// position.
    pub term: Option<TermGoal>,
}

impl LeanGoal {
    pub fn new(goals: Vec<String>, term: Option<TermGoal>) -> Self {
        Self { goals, term }
    }
}

/// The expected type of the term at a position.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TermGoal {
    /// The type, pretty-printed.
    pub goal: String,
    /// The term, in bytes of the version the request was made on.
    pub range: Range<usize>,
}

impl TermGoal {
    pub fn new(goal: impl Into<String>, range: Range<usize>) -> Self {
        Self {
            goal: goal.into(),
            range,
        }
    }
}

/// What [`LspManager::lean_goal`] would ask for a buffer: its lead, and
/// the session and open the lead has it in. Only good to compare, and only
/// with another from the same manager.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeanSession {
    server: Option<ServerId>,
    open: Option<(SessionId, IncarnationId)>,
}

/// `$/lean/plainGoal`'s reply when not `null`. Its `rendered` markdown is
/// the goals again, so it isn't read.
#[derive(Deserialize)]
struct PlainGoal {
    goals: Vec<String>,
}

/// `$/lean/plainTermGoal`'s reply when not `null`.
#[derive(Deserialize)]
struct PlainTermGoal {
    goal: String,
    range: lsp_types::Range,
}

impl LspManager {
    /// The run that would answer [`lean_goal`](Self::lean_goal) for
    /// `buffer` now.
    pub fn lean_session(&self, buffer: BufferId) -> LeanSession {
        let server = self.lead_of(buffer);
        let open = server.and_then(|server| self.active_identity(buffer, server));
        LeanSession { server, open }
    }

    /// The Lean goal at byte `offset` of open buffer `buffer`, at its
    /// `version`: the tactic goals there, else the term's expected type.
    /// `Ok(None)` if Lean has neither. See the [module](self).
    ///
    /// It doesn't borrow the manager, so it may leave the manager's lock.
    /// Dropping it cancels the request in flight.
    pub fn lean_goal(
        &self,
        buffer: BufferId,
        version: Version,
        offset: usize,
    ) -> impl Future<Output = Result<Option<LeanGoal>, LspError>> + Send + 'static + use<> {
        let commands = (self.language_id_of(buffer) == Some(LEAN))
            .then(|| self.lead_of(buffer))
            .flatten()
            .and_then(|server| self.commands(server));
        // The goal is queued now, in order with the document's sync, as
        // any document request is; the term goal only once it's answered.
        let goal =
            (commands.as_ref()).map(|commands| ask(commands, buffer, version, PLAIN_GOAL, offset));
        async move {
            let (Some(commands), Some(goal)) = (commands, goal) else {
                return Err(LspError::ServerDown);
            };
            let (reply, _) = goal.await?;
            if let Some(PlainGoal { goals }) = read(PLAIN_GOAL, reply)? {
                return Ok(Some(LeanGoal { goals, term: None }));
            }
            let (reply, admitted) =
                ask(&commands, buffer, version, PLAIN_TERM_GOAL, offset).await?;
            Ok(
                read(PLAIN_TERM_GOAL, reply)?.map(|PlainTermGoal { goal, range }| LeanGoal {
                    goals: Vec::new(),
                    term: Some(TermGoal {
                        goal,
                        range: admitted.offsets(range),
                    }),
                }),
            )
        }
    }
}

/// Request `method` at byte `offset` of `buffer`'s `version`, through the
/// actor `commands` reaches: its result as JSON, with what it was admitted
/// with. A server that has gone drops the command, and the answer with it.
fn ask(
    commands: &mpsc::UnboundedSender<Command>,
    buffer: BufferId,
    version: Version,
    method: &'static str,
    offset: usize,
) -> impl Future<Output = Result<(Value, Admitted), LspError>> + Send + 'static + use<> {
    let (answer, answered) = oneshot::channel();
    let admit: Admit = Box::new(move |admission| {
        let admitted = match admission {
            Ok(admitted) => admitted,
            Err(err) => {
                let _ = answer.send(Err(err));
                return Vec::new();
            }
        };
        let params =
            serde_json::to_value(admitted.position(offset)).expect("position params serialize");
        vec![call_raw(
            answer,
            method.to_owned(),
            params,
            move |_, reply| reply.map(|reply| (reply.result, admitted)),
        )]
    });
    let _ = commands.unbounded_send(Command::Admit {
        buffer,
        version,
        admit,
    });
    answered.map(|answer| answer.unwrap_or(Err(LspError::ServerDown)))
}

/// `reply` to `method` as `T`, or `None` if it's `null`.
fn read<T: DeserializeOwned>(method: &str, reply: Value) -> Result<Option<T>, LspError> {
    if reply.is_null() {
        return Ok(None);
    }
    serde_json::from_value(reply).map(Some).map_err(|err| {
        log::warn!("{method}: unreadable reply: {err}");
        LspError::Protocol(err.to_string())
    })
}

#[cfg(test)]
#[path = "lean_goal_tests.rs"]
mod tests;
