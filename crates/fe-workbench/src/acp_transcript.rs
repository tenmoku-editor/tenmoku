//! Claude Agent's transcript (the AI agents record, § 5 "How ACP updates
//! render in fe-chat-view", card AG12): fe-acp's [`AcpEvent`]s turned into
//! what fe-chat-view draws, so the view never depends on fe-acp.
//!
//! - A message chunk is reply text and a thought chunk thinking, streamed
//!   into the view's turn as an API reply's are ([`Shown::Reply`]).
//! - A tool call, and each update to it, is one [`ToolRow`] set in place by
//!   the call's id: its kind's icon, its title, its status, its locations
//!   and diffs root-relative (the lane's worktree mirrors the root), and the
//!   text its content carries as its output.
//! - A plan is the turn's checklist, replaced whole.
//! - A title, the configuration options and the mode go to the panel's
//!   header; the rest is dropped with a debug log.
//!
//! [`AcpTranscript`] keeps each turn as it was shown, which is what a
//! `kind: "acp"` record saves ([`AcpTurn`]) and what a reopened chat is
//! drawn from: the same rows, from the same calls, as when they streamed.
//! A session's replay on `session/load` builds one the same way, its user
//! chunks starting its turns.

use std::path::Path;

use fe_acp::{
    AcpEvent,
    schema::{
        ContentBlock, Plan, PlanEntryStatus, SessionConfigOption, SessionModeId, StopReason,
        ToolCall, ToolCallContent, ToolCallStatus, ToolKind as AcpToolKind,
    },
};
use fe_chat::{
    AcpTurn, Attachment, BlockKind, ChatEvent, ChatSettings, Conversation, ErrorKind,
    ProviderError, StopReason as ReplyStop, TurnState, render_user_content,
};
use fe_chat_view::{
    DiffPreview, PlanEntry, PlanStatus, ToolKind, ToolLocation, ToolRow, ToolStatus, ToolTitle,
};

/// What an event changes in the panel: the view's last turn, or its
/// header.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shown {
    /// Into the last turn's reply or thinking, as the API's stream does.
    Reply(ChatEvent),
    /// The last turn's row for this call, set in place.
    Row(ToolRow),
    /// The last turn's plan, whole.
    Plan(Vec<PlanEntry>),
    /// The chat's title.
    Title(String),
    /// The picker's options.
    Options(Vec<SessionConfigOption>),
    /// The picker's mode.
    Mode(SessionModeId),
}

/// Which of a turn's blocks a chunk goes into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chunk {
    Reply,
    Thinking,
}

/// One turn, as shown.
#[derive(Clone, Debug, PartialEq)]
struct Turn {
    prompt: String,
    attachments: Vec<Attachment>,
    thinking: String,
    reply: String,
    state: TurnState,
    cut_off: bool,
    calls: Vec<ToolCall>,
    plan: Option<Plan>,
    /// The block the last chunk went into, and its index in the reply.
    block: Option<(Chunk, usize)>,
    blocks: usize,
}

impl Turn {
    fn new(prompt: String, attachments: Vec<Attachment>) -> Turn {
        Turn {
            prompt,
            attachments,
            thinking: String::new(),
            reply: String::new(),
            state: TurnState::Streaming,
            cut_off: false,
            calls: Vec::new(),
            plan: None,
            block: None,
            blocks: 0,
        }
    }
}

/// A Claude Agent chat's turns as shown, built from its events.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AcpTranscript {
    turns: Vec<Turn>,
    /// Built from a session's replay: its user chunks start turns.
    replay: bool,
}

impl AcpTranscript {
    /// An empty transcript for what the adapter replays as it loads a
    /// session.
    pub(crate) fn replay() -> AcpTranscript {
        AcpTranscript {
            turns: Vec::new(),
            replay: true,
        }
    }

    /// A transcript as saved.
    pub(crate) fn from_saved(saved: &[AcpTurn]) -> AcpTranscript {
        let turns = saved.iter().map(|turn| Turn {
            prompt: turn.prompt.clone(),
            attachments: turn.attachments.clone(),
            thinking: turn.thinking.clone(),
            reply: turn.reply.clone(),
            state: turn.state.clone(),
            cut_off: turn.cut_off,
            calls: (turn.tool_calls.iter())
                .filter_map(|call| serde_json::from_value(call.clone()).ok())
                .collect(),
            plan: (turn.plan.clone()).and_then(|plan| serde_json::from_value(plan).ok()),
            block: None,
            blocks: 0,
        });
        AcpTranscript {
            turns: turns.collect(),
            replay: false,
        }
    }

    /// The turns as a record saves them: one still running as stopped.
    pub(crate) fn to_saved(&self) -> Vec<AcpTurn> {
        (self.turns.iter())
            .map(|turn| AcpTurn {
                prompt: turn.prompt.clone(),
                attachments: turn.attachments.clone(),
                thinking: turn.thinking.clone(),
                reply: turn.reply.clone(),
                state: match &turn.state {
                    TurnState::Streaming => TurnState::Stopped,
                    state => state.clone(),
                },
                cut_off: turn.cut_off,
                tool_calls: turn.calls.iter().map(json).collect(),
                plan: turn.plan.as_ref().map(json),
            })
            .collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    /// Whether the last turn is under way.
    pub(crate) fn running(&self) -> bool {
        (self.turns.last()).is_some_and(|turn| turn.state == TurnState::Streaming)
    }

    /// Begins a turn the user sent: `prompt`, with `attachments`.
    pub(crate) fn begin_turn(&mut self, prompt: String, attachments: Vec<Attachment>) {
        self.close_replayed();
        self.turns.push(Turn::new(prompt, attachments));
    }

    /// The last turn ended with `stop`, its prompt's response: what the
    /// view's turn gets, if it was still under way.
    pub(crate) fn finish(&mut self, stop: StopReason) -> Option<ChatEvent> {
        let turn = self.turns.last_mut()?;
        if turn.state != TurnState::Streaming {
            return None;
        }
        let reply_stop = match stop {
            StopReason::MaxTokens => ReplyStop::MaxTokens,
            StopReason::Refusal => ReplyStop::Refusal,
            StopReason::Cancelled => {
                turn.state = TurnState::Stopped;
                return None;
            }
            _ => ReplyStop::EndTurn,
        };
        turn.cut_off = reply_stop == ReplyStop::MaxTokens;
        turn.state = if reply_stop == ReplyStop::Refusal {
            TurnState::Refused
        } else {
            TurnState::Done
        };
        Some(ChatEvent::Finished {
            stop_reason: reply_stop,
            stop_details: None,
        })
    }

    /// The last turn was stopped by the user.
    pub(crate) fn stop(&mut self) {
        if let Some(turn) = self
            .turns
            .last_mut()
            .filter(|t| t.state == TurnState::Streaming)
        {
            turn.state = TurnState::Stopped;
        }
    }

    /// The last turn failed: what the view's turn gets.
    pub(crate) fn fail(&mut self, message: String) -> Option<ChatEvent> {
        let turn = self.turns.last_mut()?;
        if turn.state != TurnState::Streaming {
            return None;
        }
        let error = ProviderError::new(ErrorKind::Server, message);
        turn.state = TurnState::Failed(error.clone());
        Some(ChatEvent::Failed(error))
    }

    /// The replay is over: its last turn ended as replayed.
    pub(crate) fn end_replay(&mut self) {
        self.close_replayed();
        self.replay = false;
    }

    fn close_replayed(&mut self) {
        if self.replay
            && let Some(turn) = self
                .turns
                .last_mut()
                .filter(|t| t.state == TurnState::Streaming)
        {
            turn.state = TurnState::Done;
        }
    }

    /// Takes in `event`, under `worktree`: what it changes in the panel.
    pub(crate) fn apply(&mut self, event: AcpEvent, worktree: &Path) -> Vec<Shown> {
        let user = matches!(event, AcpEvent::UserMessage(_));
        let chunk = event.chunk_text().map(str::to_owned);
        match event {
            AcpEvent::UserMessage(_) => {
                // Only a replay's start turns; live, the prompt is the
                // user's own.
                if user && self.replay {
                    self.replayed_prompt(chunk.unwrap_or_default());
                }
                Vec::new()
            }
            AcpEvent::AgentMessage(_) => self.chunk(Chunk::Reply, chunk),
            AcpEvent::AgentThought(_) => self.chunk(Chunk::Thinking, chunk),
            AcpEvent::ToolCall(call) => {
                let Some(turn) = self.turns.last_mut() else {
                    return Vec::new();
                };
                let at = (turn.calls.iter()).position(|old| old.tool_call_id == call.tool_call_id);
                let call = match at {
                    Some(at) => {
                        turn.calls[at] = call;
                        &turn.calls[at]
                    }
                    None => {
                        turn.calls.push(call);
                        turn.calls.last().expect("just pushed")
                    }
                };
                vec![Shown::Row(row_of(call, worktree))]
            }
            AcpEvent::ToolCallUpdate(update) => {
                let Some(turn) = self.turns.last_mut() else {
                    return Vec::new();
                };
                let at =
                    (turn.calls.iter()).position(|old| old.tool_call_id == update.tool_call_id);
                let call = match at {
                    Some(at) => &mut turn.calls[at],
                    // An update for a call not seen: a call of its own.
                    None => {
                        let title = update.fields.title.clone().unwrap_or_default();
                        turn.calls
                            .push(ToolCall::new(update.tool_call_id.clone(), title));
                        turn.calls.last_mut().expect("just pushed")
                    }
                };
                call.update(update.fields);
                vec![Shown::Row(row_of(call, worktree))]
            }
            AcpEvent::Plan(plan) => {
                let Some(turn) = self.turns.last_mut() else {
                    return Vec::new();
                };
                let entries = plan_entries(&plan);
                turn.plan = Some(plan);
                vec![Shown::Plan(entries)]
            }
            AcpEvent::ModeChanged(mode) => vec![Shown::Mode(mode)],
            AcpEvent::ConfigOptions(options) => vec![Shown::Options(options)],
            AcpEvent::TitleChanged(title) => title.map(Shown::Title).into_iter().collect(),
            AcpEvent::Ignored(name) => {
                log::debug!("Claude Agent: {name} isn't shown");
                Vec::new()
            }
        }
    }

    /// A replayed user chunk: the prompt of a new turn, or more of the
    /// last one's while no reply came yet.
    fn replayed_prompt(&mut self, text: String) {
        let continues = (self.turns.last()).is_some_and(|turn| {
            turn.state == TurnState::Streaming
                && turn.block.is_none()
                && turn.calls.is_empty()
                && turn.plan.is_none()
        });
        match self.turns.last_mut() {
            Some(turn) if continues => turn.prompt.push_str(&text),
            _ => self.begin_turn(text, Vec::new()),
        }
    }

    /// A message or thought chunk's text into the last turn, a new block
    /// begun when the last chunk went elsewhere. Once the turn ended (Stop,
    /// before its cancellation's response) none is kept: the view's turn
    /// ended too, and what's saved is what showed.
    fn chunk(&mut self, kind: Chunk, text: Option<String>) -> Vec<Shown> {
        let (Some(turn), Some(mut text)) = (self.turns.last_mut(), text) else {
            return Vec::new();
        };
        if turn.state != TurnState::Streaming {
            log::debug!("Claude Agent: a chunk after its turn ended isn't kept");
            return Vec::new();
        }
        let mut shown = Vec::new();
        let index = match turn.block {
            Some((last, index)) if last == kind => index,
            _ => {
                let index = turn.blocks;
                turn.blocks += 1;
                turn.block = Some((kind, index));
                let (block_kind, already) = match kind {
                    Chunk::Reply => (BlockKind::Text, &turn.reply),
                    Chunk::Thinking => (BlockKind::Thinking, &turn.thinking),
                };
                // Text resumed after a tool call reads as a new paragraph.
                if !already.is_empty() {
                    text.insert_str(0, "\n\n");
                }
                shown.push(Shown::Reply(ChatEvent::BlockStarted {
                    index,
                    kind: block_kind,
                }));
                index
            }
        };
        let event = match kind {
            Chunk::Reply => {
                turn.reply.push_str(&text);
                ChatEvent::TextDelta { index, text }
            }
            Chunk::Thinking => {
                turn.thinking.push_str(&text);
                ChatEvent::ThinkingDelta { index, text }
            }
        };
        shown.push(Shown::Reply(event));
        shown
    }

    /// The transcript as the view's conversation draws it: each turn's
    /// prompt, thinking, reply and end. Nothing is ever sent from it.
    pub(crate) fn conversation(&self) -> Conversation {
        let settings = ChatSettings {
            show_thinking: true,
            ..ChatSettings::default()
        };
        let mut conversation = Conversation::new(&settings);
        for turn in &self.turns {
            conversation.begin_turn(
                render_user_content(&turn.prompt, &[]),
                turn.attachments.clone(),
            );
            let blocks = [
                (BlockKind::Thinking, &turn.thinking),
                (BlockKind::Text, &turn.reply),
            ];
            for (index, (kind, text)) in blocks.into_iter().enumerate() {
                if text.is_empty() {
                    continue;
                }
                let delta = match kind {
                    BlockKind::Thinking => ChatEvent::ThinkingDelta {
                        index,
                        text: text.clone(),
                    },
                    _ => ChatEvent::TextDelta {
                        index,
                        text: text.clone(),
                    },
                };
                conversation.apply(ChatEvent::BlockStarted { index, kind });
                conversation.apply(delta);
            }
            let finished = |stop_reason| ChatEvent::Finished {
                stop_reason,
                stop_details: None,
            };
            match &turn.state {
                TurnState::Done if turn.cut_off => {
                    conversation.apply(finished(ReplyStop::MaxTokens));
                }
                TurnState::Done => conversation.apply(finished(ReplyStop::EndTurn)),
                TurnState::Refused => conversation.apply(finished(ReplyStop::Refusal)),
                TurnState::Failed(error) => conversation.apply(ChatEvent::Failed(error.clone())),
                TurnState::Streaming | TurnState::Stopped => conversation.stop(),
            }
        }
        conversation
    }

    /// Each turn's rows and plan, by turn, as they were shown.
    pub(crate) fn rows(&self, worktree: &Path) -> Vec<(Vec<ToolRow>, Vec<PlanEntry>)> {
        (self.turns.iter())
            .map(|turn| {
                let rows = turn.calls.iter().map(|call| row_of(call, worktree));
                let plan = turn.plan.as_ref().map(plan_entries).unwrap_or_default();
                (rows.collect(), plan)
            })
            .collect()
    }
}

/// A call's row: its kind's icon, title, status, locations, diffs and
/// output, paths under `worktree` root-relative.
pub(crate) fn row_of(call: &ToolCall, worktree: &Path) -> ToolRow {
    let kind = match call.kind {
        AcpToolKind::Read => ToolKind::Read,
        AcpToolKind::Edit | AcpToolKind::Delete | AcpToolKind::Move => ToolKind::Edit,
        AcpToolKind::Search => ToolKind::Search,
        AcpToolKind::Execute => ToolKind::Execute,
        AcpToolKind::Think => ToolKind::Think,
        AcpToolKind::Fetch => ToolKind::Fetch,
        _ => ToolKind::Other,
    };
    let status = match call.status {
        ToolCallStatus::InProgress => ToolStatus::Running,
        ToolCallStatus::Completed => ToolStatus::Done,
        ToolCallStatus::Failed => ToolStatus::Failed,
        _ => ToolStatus::Pending,
    };
    let mut row = ToolRow::new(
        call.tool_call_id.0.to_string(),
        kind,
        ToolTitle::Titled(call.title.clone()),
        status,
    );
    row.locations = (call.locations.iter())
        .map(|location| ToolLocation {
            path: shown_path(&location.path, worktree),
            row: location.line,
        })
        .collect();
    let mut output = Vec::new();
    for content in &call.content {
        match content {
            ToolCallContent::Diff(diff) => row.diffs.push(DiffPreview {
                path: shown_path(&diff.path, worktree),
                old_text: diff.old_text.clone(),
                new_text: diff.new_text.clone(),
            }),
            ToolCallContent::Content(content) => {
                if let ContentBlock::Text(text) = &content.content {
                    output.push(text.text.clone());
                }
            }
            _ => {}
        }
    }
    row.output = (!output.is_empty()).then(|| output.join("\n"));
    row
}

/// `path` as a row shows it: relative to the lane's worktree, which
/// mirrors the root; as given when it's elsewhere.
fn shown_path(path: &Path, worktree: &Path) -> String {
    match path.strip_prefix(worktree) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative.to_string_lossy().into_owned(),
        _ => path.to_string_lossy().into_owned(),
    }
}

fn plan_entries(plan: &Plan) -> Vec<PlanEntry> {
    (plan.entries.iter())
        .map(|entry| PlanEntry {
            text: entry.content.clone(),
            status: match entry.status {
                PlanEntryStatus::InProgress => PlanStatus::InProgress,
                PlanEntryStatus::Completed => PlanStatus::Completed,
                _ => PlanStatus::Pending,
            },
        })
        .collect()
}

/// One of the protocol's types as JSON, for the record.
fn json(value: &impl serde::Serialize) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
}

#[cfg(test)]
#[path = "chat_agent_tests.rs"]
mod chat_agent_tests;
