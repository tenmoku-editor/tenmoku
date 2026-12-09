//! [`ChatView`]: the transcript above, the attachments and the composer
//! below, and the stream that fills the last turn.
//!
//! A hosted view ([`ChatView::hosted`], for Claude Agent chats) has no
//! provider and builds no request: its turns are a transcript the host
//! fills. A send begins a turn and asks the host to run it
//! ([`ChatViewEvent::PromptRequested`]); the host streams what comes into
//! it ([`ChatView::apply_reply`]) and sets its rows as an API turn's.

use std::collections::{HashMap, HashSet};
use std::mem::{Discriminant, discriminant};
use std::sync::Arc;

use fe_buffer::{Buffer, BufferEvent, EditKind, Origin, Subscription as BufferSubscription};
use fe_chat::{
    Attachment, AttachmentKind, BlockKind, Budgeted, ChatEvent, ChatProvider, ChatRequest,
    ChatSettings, ContextItem, ContextKind, Conversation, Effort, ErrorKind, Fit, NotRun,
    ProviderError, ToolResult, ToolSpec, Turn, TurnState, budget, build_request,
    render_user_content, round_request,
};
use fe_editor::EditorModel;
use fe_gpui::{EditorSettings, EditorTheme, EditorView, editor_palette};
use futures::StreamExt as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, canvas, div,
    prelude::FluentBuilder as _, px, relative,
};
use kiln::{Cx, ViewCommands};
use kiln_l10n::{Text, text, tr, verbatim};
use kiln_ui::{Button, ScrollArea, UiTheme, h_flex, ui_theme, v_flex};
use serde_json::Value;

use crate::{
    COMPOSER_CONTEXT,
    reply::{self, BlockState, CodeBlock, CodeSpan, CodeSpans, Documents, HeaderAt},
    setup::{ChatSetup, SETUP_SELECTOR},
    setup_steps::{SetupStep, SetupSteps, StepAt},
    tool_rows::{PermissionAnswer, Tools},
};

/// The context window the meter measures against.
/// The message a stream that ends without saying how is stored as: the
/// catalogue key, resolved when the banner is drawn.
const REPLY_ENDED_EARLY: &str = "chat-view-reply-ended-early";

const CONTEXT_WINDOW: u64 = 1_000_000;

/// How many rows the composer grows to before it scrolls.
const COMPOSER_ROWS: u32 = 10;

/// How near the bottom, in pixels, the transcript counts as at the tail.
const TAIL_SLACK: f32 = 4.;

/// The context budget until the host sets one: `chat.context_budget`'s
/// default.
const CONTEXT_BUDGET: u32 = 32_000;

/// What the view sends with each request that the conversation doesn't
/// fix itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatOptions {
    /// The most tokens a reply may take (`chat.max_tokens`).
    pub max_tokens: u32,
    /// Whether the provider may fall back to another model
    /// (`chat.fallbacks`), which the first-run notice says.
    pub fallbacks: bool,
}

impl Default for ChatOptions {
    fn default() -> ChatOptions {
        ChatOptions {
            max_tokens: ChatSettings::default().max_tokens,
            fallbacks: true,
        }
    }
}

/// What the view asks its host for, and tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatViewEvent {
    /// The user asked to set the API key: no key, or a 401.
    SetKeyRequested,
    /// The user asked for the chat settings: a 404 names a model the key
    /// can't use.
    SettingsRequested,
    /// The user dismissed the first-run notice.
    NoticeDismissed,
    /// A turn ended, however it did: done, stopped, refused or failed.
    TurnFinished,
    /// Turn `turn`'s reply finished asking for tools, which the host runs:
    /// it answers each of [`Conversation::pending_calls`] with
    /// [`ChatView::add_tool_result`], then sends the next round
    /// ([`ChatView::next_round`]) or ends the turn ([`ChatView::end_round`],
    /// [`ChatView::withdraw_tools`]). Until then the turn is busy, as while
    /// it streams, and Stop ends it.
    ToolCallsWaiting { turn: usize },
    /// The user asked to attach a file: typed `@` at the start of a word,
    /// which the view takes back out, or pressed Attach.
    AttachFileRequested,
    /// The user clicked a link in a reply to `path`, relative to the
    /// project, with a `#L12` fragment naming `row`, 1-based.
    OpenPath { path: String, row: Option<u32> },
    /// The user pressed Apply on code block `block` of turn `turn`'s reply:
    /// see [`ChatView::code_block`].
    ApplyBlock { turn: usize, block: usize },
    /// The user pressed Review Changes on turn `turn`'s footer: its reply
    /// holds two or more code blocks for files.
    ReviewChanges { turn: usize },
    /// A hosted view's user sent turn `turn`, `content` as
    /// [`render_user_content`] renders it: the host runs it, streaming what
    /// comes into it with [`ChatView::apply_reply`].
    PromptRequested { turn: usize, content: Vec<Value> },
    /// The user pressed action `action` of the state shown in place of the
    /// composer's send ([`ChatView::block_send`]).
    BlockedAction { action: usize },
}

/// Why a send can't go, shown in place of the composer's send with its
/// actions: the host's text, and what its buttons say.
#[derive(Clone, Debug, PartialEq)]
struct SendBlock {
    text: String,
    /// More about it, shown under it: an error's details.
    details: Option<String>,
    /// Its buttons' labels, in order: a press emits
    /// [`ChatViewEvent::BlockedAction`] with the button's index.
    actions: Vec<Text>,
}

/// How a turn was made in a view: what [`ChatView::was_sent`] and
/// [`ChatView::retry_of`] answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TurnOrigin {
    /// Sent from the composer, with the chips there then.
    Sent,
    /// Retry sent turn `of` again, with its context as still authorized.
    Retry(usize),
}

/// The record's § 14 line under a turn, and what its button does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Banner {
    pub text: String,
    pub action: Option<BannerAction>,
    /// Whether it reports an error, shown in the error colour.
    pub error: bool,
}

/// A banner's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerAction {
    /// Set API Key: emits [`ChatViewEvent::SetKeyRequested`].
    SetKey,
    /// Open Settings: emits [`ChatViewEvent::SettingsRequested`].
    OpenSettings,
    /// Retry: [`RetryTurn`].
    Retry,
    /// Edit: the turn's question back in the composer and its attachments
    /// back as chips, to change and send again.
    Edit,
    /// Remove Attachments: as Edit, for a request too large, so that some
    /// of its attachments can be taken off before it goes again.
    RemoveAttachments,
}

impl BannerAction {
    fn label(self) -> Text {
        match self {
            BannerAction::SetKey => text!("chat-view-action-set-key"),
            BannerAction::OpenSettings => text!("chat-view-action-open-settings"),
            BannerAction::Retry => text!("chat-view-action-retry"),
            BannerAction::Edit => text!("chat-view-action-edit"),
            BannerAction::RemoveAttachments => text!("chat-view-action-remove-attachments"),
        }
    }
}

/// What a turn shows, as the transcript draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnDisplay {
    /// The user's question: the last block of what was sent.
    pub question: String,
    /// The attachments' labels.
    pub attachments: Vec<String>,
    /// The summarised reasoning, when the chat shows thinking and the
    /// reply has some.
    pub thinking: Option<String>,
    /// The reply's text as it streamed.
    pub reply: String,
    /// The model that answered, when it isn't the one asked for.
    pub answered_by: Option<String>,
    pub banner: Option<Banner>,
}

/// A chat: its transcript, the attachments waiting to be sent and a
/// composer, over `provider`.
pub struct ChatView {
    provider: Option<Arc<dyn ChatProvider>>,
    conversation: Conversation,
    options: ChatOptions,
    /// The models whose effort changes through an effort-only system
    /// message.
    effort_message_models: &'static [&'static str],
    composer: Entity<EditorView>,
    /// The composer buffer's edits, to tell an `@` typed.
    composer_edits: BufferSubscription,
    /// What the user attached, in the order attached, and those still
    /// being read.
    attachments: Vec<Slot>,
    /// The next [`ChatView::reserve`]'s id.
    next_slot: u64,
    /// What the host gathers by itself: see [`ChatView::set_context`].
    context: Vec<ContextItem>,
    /// The kinds of the host's items the user took off, until the next
    /// send.
    dismissed: HashSet<Discriminant<ContextKind>>,
    /// The user's items the user took off, until the next send: the host's
    /// they stand for stay off with them, gathered then or later.
    removed: Vec<ContextItem>,
    /// For each turn sent from this view, by index, which of its items
    /// the user attached, rather than the host gathered: Edit brings back
    /// only those.
    attached: HashMap<usize, Vec<bool>>,
    /// The authorization generation the host set ([`ChatView::set_authorization`])
    /// when each turn, by index, was sent: its context is only good for a
    /// Retry under the same one.
    sent_under: HashMap<usize, u64>,
    /// How each turn made in this view, by index, was made: see
    /// [`ChatView::was_sent`] and [`ChatView::retry_of`].
    origins: HashMap<usize, TurnOrigin>,
    /// The authorization generation now: the host counts a change of root,
    /// of trust or of `buffer.read` grant.
    authorization: u64,
    /// The tokens a turn's context may take.
    context_budget: u32,
    notice: bool,
    /// The reply streaming in: dropping it drops the stream, which cancels
    /// the request.
    stream: Option<Task<()>>,
    scroll: ScrollHandle,
    /// Where the replies' code blocks are drawn in the transcript.
    code_spans: CodeSpans,
    /// The code block whose header is pinned over the transcript's top, as
    /// last drawn.
    pinned: Option<CodeSpan>,
    /// What came of applying each reply code block, by `(turn, block)`, as
    /// the host set it.
    block_states: HashMap<(usize, usize), BlockState>,
    tail: Tail,
    /// The turns whose thinking is open.
    thinking_open: HashSet<usize>,
    /// The replies and thinking as Markdown, parsed as they're drawn.
    documents: Documents,
    /// The host's tool rows, plans and permission prompts.
    pub(crate) tools: Tools,
    /// A transcript the host fills, with no provider behind it.
    hosted: bool,
    /// Why sending can't go, as the host set it.
    blocked: Option<SendBlock>,
    /// The host's chooser, shown while the chat can't send and has no
    /// turns ([`ChatView::set_setup`]).
    pub(crate) setup: Option<ChatSetup>,
    /// Whether the user asked for the chooser ([`ChatView::ask_setup`]).
    pub(crate) asked: bool,
    /// The host's guided setup, shown in the chooser's place
    /// ([`ChatView::set_setup_steps`]).
    pub(crate) steps: Option<SetupSteps>,
    /// The host's step under the state in place of the send
    /// ([`ChatView::set_block_step`]).
    pub(crate) block_step: Option<SetupStep>,
    /// The last Copy pressed in a step, which reads Copied.
    pub(crate) copied: Option<(StepAt, usize)>,
    _composer_changed: Subscription,
}

impl EventEmitter<ChatViewEvent> for ChatView {}

/// The context the user took off a view's next message.
#[derive(Clone, Debug, Default)]
pub struct ContextChoices {
    dismissed: HashSet<Discriminant<ContextKind>>,
    removed: Vec<ContextItem>,
}

/// One of the user's attachments: ready, or still being read.
#[derive(Clone, Debug)]
enum Slot {
    Ready(ContextItem),
    Reading {
        id: u64,
        kind: ContextKind,
        label: String,
    },
}

impl Slot {
    fn ready(&self) -> Option<&ContextItem> {
        match self {
            Slot::Ready(item) => Some(item),
            Slot::Reading { .. } => None,
        }
    }
}

#[kiln::command(context = "chat")]
impl ChatView {
    /// Send Message
    ///
    /// Sends the composer's text with the chips' items as the context
    /// budget leaves them, and empties the composer and the attachments.
    /// The host's items the user took off come back. Does nothing with no
    /// text, no provider, while a reply streams, while an attachment is
    /// being read or while a permission prompt waits. With the composer
    /// empty and a prompt waiting, allows the first prompt once, if it
    /// offers that: Enter allows once.
    #[command(id = "chat.send")]
    pub fn send_message(&mut self, cx: &mut Cx<Self>) {
        let text = self.composer_text(cx);
        if !self.waiting_permissions().is_empty() {
            if text.trim().is_empty() {
                self.answer_first_permission(PermissionAnswer::AllowOnce, cx);
            }
            return;
        }
        if text.trim().is_empty() || self.is_streaming() || !self.can_send() || self.reading() {
            return;
        }
        let hosts = self.chip_items().len() - self.attachments().len();
        let (items, mine): (Vec<ContextItem>, Vec<bool>) = (self.chips().into_iter())
            .filter(Budgeted::sent)
            .map(|chip| (chip.item, chip.index >= hosts))
            .unzip();
        self.attachments.clear();
        self.dismissed.clear();
        self.removed.clear();
        let user_content = render_user_content(&text, &items);
        let attachments = items.iter().map(attachment_of).collect();
        self.set_composer_text("", cx);
        self.attached.insert(self.conversation.turns.len(), mine);
        self.sent_under
            .insert(self.conversation.turns.len(), self.authorization);
        if self.hosted {
            self.start_hosted_turn(user_content, attachments, cx);
            return;
        }
        self.start_turn(TurnOrigin::Sent, user_content, attachments, cx);
    }

    /// Stop Reply
    ///
    /// Stops the reply streaming in, keeping what came. With a permission
    /// prompt waiting, denies the first one instead: Escape denies.
    #[command(id = "chat.stop")]
    pub fn stop_reply(&mut self, cx: &mut Cx<Self>) {
        if self.answer_first_permission(PermissionAnswer::Deny, cx) {
            return;
        }
        self.stop(cx);
    }

    /// Retry
    ///
    /// Sends the last turn again as a new turn, if it failed or was
    /// refused. A later round's failure, the rounds before it sent, sends
    /// that round's request again instead.
    #[command(id = "chat.retry")]
    pub fn retry_turn(&mut self, cx: &mut Cx<Self>) {
        if self.is_streaming() || self.provider.is_none() {
            return;
        }
        let Some(turn) = self
            .conversation
            .turns
            .last()
            .filter(|turn| retryable(turn))
        else {
            return;
        };
        // A later round's failure sends its request again, byte for byte:
        // the rounds before it were sent.
        let later = !turn.rounds.is_empty() && matches!(turn.state, TurnState::Failed(_));
        if later && self.conversation.retry_round() {
            self.stream_round(cx);
            return;
        }
        let Some(turn) = self.conversation.turns.last() else {
            return;
        };
        // The context is rebuilt from what is authorized now, not copied
        // from the failed turn: the host's items stand only while the host
        // still gathers them, and the user's only while the host hasn't
        // cleared them (a root, trust or `buffer.read` change does).
        let last = self.conversation.turns.len() - 1;
        let question = question_of(turn);
        let flags = self.attached.get(&last).cloned().unwrap_or_default();
        // Nothing sent under another authorization generation is sent
        // again, whatever it matches now: the same relative path may be
        // another root's file.
        let current = self.sent_under.get(&last) == Some(&self.authorization);
        let (items, mine): (Vec<ContextItem>, Vec<bool>) = items_of(turn)
            .into_iter()
            .filter(|_| current)
            .zip(flags.into_iter().chain(std::iter::repeat(false)))
            .filter(|(item, mine)| {
                *mine
                    || (self.context.iter())
                        .any(|host| host.kind == item.kind || covers(item, host))
            })
            .unzip();
        let user_content = render_user_content(&question, &items);
        let attachments = items.iter().map(attachment_of).collect();
        self.attached.insert(last + 1, mine);
        self.sent_under.insert(last + 1, self.authorization);
        self.start_turn(TurnOrigin::Retry(last), user_content, attachments, cx);
    }
}

impl ChatView {
    /// A view of `conversation` over `provider`.
    ///
    /// A turn of `conversation` still streaming (a copy taken mid-turn) has
    /// no stream or host behind it here: it's stopped as Stop would stop
    /// it, its finished text kept and its waiting calls answered.
    pub fn new(
        provider: Arc<dyn ChatProvider>,
        conversation: Conversation,
        options: ChatOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChatView {
        ChatView::make(Some(provider), conversation, options, window, cx)
    }

    /// A hosted view of `conversation`: a transcript the host fills, with
    /// no provider and no request ever built from it (see the module docs).
    /// A turn still under way in `conversation` is stopped, as in
    /// [`ChatView::new`].
    pub fn hosted(
        conversation: Conversation,
        options: ChatOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChatView {
        let mut view = ChatView::make(None, conversation, options, window, cx);
        view.hosted = true;
        view
    }

    pub(crate) fn make(
        provider: Option<Arc<dyn ChatProvider>>,
        mut conversation: Conversation,
        options: ChatOptions,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChatView {
        conversation.stop();
        let composer = ChatView::composer_editor(cx);
        let composer_edits = composer.update(cx, |composer, _| {
            composer.model_mut().buffer_mut().subscribe()
        });
        // It grows as it's typed into.
        let composer_changed = cx.observe(&composer, |this, _, cx| {
            this.composer_edited(cx);
            cx.notify();
        });
        let scroll = ScrollHandle::new();
        ChatView {
            provider,
            conversation,
            options,
            effort_message_models: &[],
            composer,
            composer_edits,
            attachments: Vec::new(),
            next_slot: 0,
            context: Vec::new(),
            dismissed: HashSet::new(),
            removed: Vec::new(),
            attached: HashMap::new(),
            sent_under: HashMap::new(),
            origins: HashMap::new(),
            authorization: 0,
            context_budget: CONTEXT_BUDGET,
            notice: false,
            stream: None,
            code_spans: CodeSpans::new(&scroll),
            pinned: None,
            block_states: HashMap::new(),
            scroll,
            tail: Tail::Off,
            thinking_open: HashSet::new(),
            documents: Documents::default(),
            tools: Tools::default(),
            hosted: false,
            blocked: None,
            setup: None,
            asked: false,
            steps: None,
            block_step: None,
            copied: None,
            _composer_changed: composer_changed,
        }
    }

    /// An editor like the chat composer's: several lines, wrapped, with no
    /// gutter and no vim keys. The AI Changes request box is one too.
    pub fn composer_editor(cx: &mut App) -> Entity<EditorView> {
        let theme = EditorTheme::from_palette(&editor_palette(cx), &EditorSettings::default(), cx);
        cx.new(|cx| {
            let mut model = EditorModel::new(Buffer::new(""), None);
            model.set_soft_wrap(true);
            let mut view = EditorView::new(model, theme, cx);
            view.set_gutter(false, cx);
            view.set_vim_off(true, cx);
            view
        })
    }

    /// Whether this is a hosted view ([`ChatView::hosted`]).
    pub fn is_hosted(&self) -> bool {
        self.hosted
    }

    /// Whether a send can go, as far as the view goes: a provider, or a
    /// host, and nothing in the send's place.
    fn can_send(&self) -> bool {
        (self.provider.is_some() || self.hosted) && self.blocked.is_none() && !self.setup_shown()
    }

    /// Sets the chooser shown in place of the empty transcript while the
    /// chat can't send (see [`crate::setup`]): a view with no provider
    /// shows it, or with `None` the no-key state's heading and Set API Key
    /// button; a hosted view shows it only while it is set, and sends
    /// nothing meanwhile. A chat with turns never shows it.
    pub fn set_setup(&mut self, setup: Option<ChatSetup>, cx: &mut Context<Self>) {
        if self.setup != setup {
            self.setup = setup;
            self.lock_composer(cx);
            cx.notify();
        }
    }

    /// The chooser set by the host.
    pub fn setup(&self) -> Option<&ChatSetup> {
        self.setup.as_ref()
    }

    /// Whether the chooser would show with one set: the chat has no turns
    /// and is hosted or has no provider. A host reads it to know whether
    /// to find out its rows' state.
    pub fn setup_wanted(&self) -> bool {
        self.conversation.turns.is_empty() && (self.hosted || self.provider.is_none())
    }

    /// Whether the chooser, or the guided setup, shows in place of the
    /// transcript now: nothing sends meanwhile.
    pub fn setup_shown(&self) -> bool {
        self.asked
            || self.setup_wanted() && (!self.hosted || self.setup.is_some() || self.steps.is_some())
    }

    /// Shows the chooser because the user asked for it: whether or not the
    /// chat can send, over its turns too, in the guided setup's place, with
    /// a Close button. Choosing a row, Close or
    /// [`ChatView::close_setup`] ends it.
    pub fn ask_setup(&mut self, cx: &mut Context<Self>) {
        if !self.asked {
            self.asked = true;
            self.lock_composer(cx);
            cx.notify();
        }
    }

    /// Ends what [`ChatView::ask_setup`] showed: the chat is as it was.
    pub fn close_setup(&mut self, cx: &mut Context<Self>) {
        if self.asked {
            self.asked = false;
            self.lock_composer(cx);
            cx.notify();
        }
    }

    /// Whether the chooser shows because the user asked for it.
    pub fn setup_asked(&self) -> bool {
        self.asked
    }

    /// Sets the guided setup (see [`crate::setup_steps`]), shown in the
    /// chooser's place while the chat has no turns: nothing sends while it
    /// shows, but the composer stays open and keeps what's typed, which
    /// sends once the host takes it away.
    pub fn set_setup_steps(&mut self, steps: Option<SetupSteps>, cx: &mut Context<Self>) {
        if self.steps != steps {
            // Copied was for the steps as they were.
            if self.steps.as_ref().map(|old| &old.steps) != steps.as_ref().map(|new| &new.steps) {
                self.copied = self.copied.filter(|(at, _)| *at == StepAt::Block);
            }
            self.steps = steps;
            self.lock_composer(cx);
            cx.notify();
        }
    }

    /// The guided setup set by the host.
    pub fn setup_steps(&self) -> Option<&SetupSteps> {
        self.steps.as_ref()
    }

    /// Whether the guided setup shows now.
    pub fn setup_steps_shown(&self) -> bool {
        !self.asked && self.setup_wanted() && self.steps.is_some()
    }

    /// Sets the step shown under the state in place of the send, while one
    /// shows ([`ChatView::block_send`]): a link to a step of the guided
    /// setup, with its buttons.
    pub fn set_block_step(&mut self, step: Option<SetupStep>, cx: &mut Context<Self>) {
        if self.block_step != step {
            self.block_step = step;
            self.copied = self.copied.filter(|(at, _)| *at != StepAt::Block);
            cx.notify();
        }
    }

    /// The step under the state in place of the send, as set; it shows only
    /// while a state does.
    pub fn block_step(&self) -> Option<&SetupStep> {
        self.block_step.as_ref()
    }

    /// Whether the composer is read-only: nothing can send for want of a
    /// provider, or for the chooser in a hosted view. The guided setup
    /// leaves it open.
    fn locked(&self) -> bool {
        !self.setup_steps_shown()
            && ((self.provider.is_none() && !self.hosted) || (self.hosted && self.setup_shown()))
    }

    fn lock_composer(&mut self, cx: &mut Context<Self>) {
        let read_only = self.locked();
        self.composer
            .update(cx, |composer, cx| composer.set_read_only(read_only, cx));
    }

    /// Shows why a send can't go in place of the composer's send: `text`,
    /// `details` under it, and buttons labelled `actions`, whose presses
    /// emit [`ChatViewEvent::BlockedAction`]. While it shows nothing is
    /// sent, and the composer keeps its text.
    pub fn block_send(
        &mut self,
        text: String,
        details: Option<String>,
        actions: Vec<Text>,
        cx: &mut Context<Self>,
    ) {
        let block = Some(SendBlock {
            text,
            details,
            actions,
        });
        if self.blocked != block {
            self.blocked = block;
            cx.notify();
        }
    }

    /// Takes away what [`ChatView::block_send`] showed.
    pub fn unblock_send(&mut self, cx: &mut Context<Self>) {
        if self.blocked.take().is_some() {
            cx.notify();
        }
    }

    /// What shows in place of the composer's send: its text and details.
    pub fn send_blocked(&self) -> Option<(&str, Option<&str>)> {
        (self.blocked.as_ref()).map(|block| (block.text.as_str(), block.details.as_deref()))
    }

    /// Presses action `action` of the state in place of the send, as its
    /// button does.
    pub fn press_blocked_action(&mut self, action: usize, cx: &mut Context<Self>) {
        if (self.blocked.as_ref()).is_some_and(|block| action < block.actions.len()) {
            cx.emit(ChatViewEvent::BlockedAction { action });
        }
    }

    /// Sends `text` as the chat's next message, as [`ChatView::send_message`]
    /// would send the composer's, but with no context items, and leaving the
    /// composer, the attachments and the context choices as they are.
    /// Whether it went: not with no text, no provider, while a reply
    /// streams or while a permission prompt waits.
    pub fn send_instruction(&mut self, text: &str, cx: &mut Cx<Self>) -> bool {
        if text.trim().is_empty()
            || !self.waiting_permissions().is_empty()
            || self.is_streaming()
            || !self.can_send()
        {
            return false;
        }
        let user_content = render_user_content(text, &[]);
        self.attached
            .insert(self.conversation.turns.len(), Vec::new());
        self.sent_under
            .insert(self.conversation.turns.len(), self.authorization);
        if self.hosted {
            self.start_hosted_turn(user_content, Vec::new(), cx);
        } else {
            self.start_turn(TurnOrigin::Sent, user_content, Vec::new(), cx);
        }
        true
    }

    /// Begins a hosted turn of `user_content` and asks the host to run it.
    fn start_hosted_turn(
        &mut self,
        user_content: Vec<Value>,
        attachments: Vec<Attachment>,
        cx: &mut Context<Self>,
    ) {
        let turn = self.conversation.turns.len();
        self.origins.insert(turn, TurnOrigin::Sent);
        (self.conversation).begin_turn(user_content.clone(), attachments);
        self.tail = Tail::Jump;
        cx.emit(ChatViewEvent::PromptRequested {
            turn,
            content: user_content,
        });
        cx.notify();
    }

    /// Streams `event` into a hosted view's turn under way, as a provider's
    /// stream would ([`Conversation::apply`]); the turn ending ends it as a
    /// streamed reply's end does ([`ChatViewEvent::TurnFinished`]). Ignored
    /// in a view with a provider, and with no turn under way.
    pub fn apply_reply(&mut self, event: ChatEvent, cx: &mut Context<Self>) {
        if !self.hosted || self.conversation.streaming_turn().is_none() {
            return;
        }
        self.conversation.apply(event);
        if self.conversation.streaming_turn().is_none() {
            self.end_turn(cx);
        }
        cx.notify();
    }

    pub fn conversation(&self) -> &Conversation {
        &self.conversation
    }

    /// Sets the models whose effort changes through an effort-only system
    /// message ([`ChatSettings::effort_message_models`]); none until set.
    pub fn set_effort_message_models(&mut self, models: &'static [&'static str]) {
        self.effort_message_models = models;
    }

    /// Picks the model the chat's next turn asks for. Earlier turns stay
    /// as they were sent.
    pub fn set_model(&mut self, model: String, cx: &mut Context<Self>) {
        if self.conversation.model != model {
            self.conversation.set_model(model);
            cx.notify();
        }
    }

    /// Picks the effort the chat's next turn asks for. Earlier turns stay
    /// as they were sent.
    pub fn set_effort(&mut self, effort: Effort, cx: &mut Context<Self>) {
        if self.conversation.effort != effort {
            self.conversation.set_effort(effort);
            cx.notify();
        }
    }

    /// Sets the provider, or with `None` shows the no-key state: the
    /// composer disabled and a Set API Key button. A reply already
    /// streaming goes on from the provider it came from. A hosted view has
    /// none, and stays so.
    pub fn set_provider(
        &mut self,
        provider: Option<Arc<dyn ChatProvider>>,
        cx: &mut Context<Self>,
    ) {
        if self.hosted {
            return;
        }
        self.provider = provider;
        self.lock_composer(cx);
        cx.notify();
    }

    /// Adds `item` to what the next message sends, as a chip, until it's
    /// sent or taken off.
    pub fn attach(&mut self, item: ContextItem, cx: &mut Context<Self>) {
        self.attachments.push(Slot::Ready(item));
        cx.notify();
    }

    /// Keeps the place of an attachment the host is still reading, its
    /// chip saying so under `label`, and gives back the id to
    /// [`ChatView::fill`] it by. Nothing is sent until it's filled.
    pub fn reserve(&mut self, kind: ContextKind, label: String, cx: &mut Context<Self>) -> u64 {
        let id = self.next_slot;
        self.next_slot += 1;
        self.attachments.push(Slot::Reading { id, kind, label });
        cx.notify();
        id
    }

    /// Puts `item` in reservation `id`'s place, or with `None` takes the
    /// reservation off. Does nothing if it's gone: taken off meanwhile.
    pub fn fill(&mut self, id: u64, item: Option<ContextItem>, cx: &mut Context<Self>) {
        let at = (self.attachments.iter())
            .position(|slot| matches!(slot, Slot::Reading { id: reading, .. } if *reading == id));
        let Some(at) = at else {
            return;
        };
        match item {
            Some(item) => self.attachments[at] = Slot::Ready(item),
            None => {
                self.attachments.remove(at);
            }
        }
        cx.notify();
    }

    /// Whether an attachment is still being read.
    pub fn reading(&self) -> bool {
        (self.attachments.iter()).any(|slot| matches!(slot, Slot::Reading { .. }))
    }

    /// What the user attached to the next message, read.
    pub fn attachments(&self) -> Vec<ContextItem> {
        (self.attachments.iter())
            .filter_map(Slot::ready)
            .cloned()
            .collect()
    }

    /// Sets what the host gathered by itself for the next message, in place
    /// of what it gathered before. Each shows as a chip unless the user
    /// took one of its kind off since the last send.
    pub fn set_context(&mut self, items: Vec<ContextItem>, cx: &mut Context<Self>) {
        if self.context != items {
            self.context = items;
            cx.notify();
        }
    }

    /// What the host gathered, whether its chips show or not.
    pub fn context(&self) -> &[ContextItem] {
        &self.context
    }

    /// Sets the tokens a turn's context may take (`chat.context_budget`).
    pub fn set_context_budget(&mut self, limit: u32, cx: &mut Context<Self>) {
        self.context_budget = limit;
        cx.notify();
    }

    /// The chips, in the order sent: the host's items the user hasn't
    /// taken off, then the user's, as the context budget leaves them.
    /// Each one's `index` is into that list, the host's first.
    pub fn chips(&self) -> Vec<Budgeted> {
        budget(&self.chip_items(), self.context_budget)
    }

    /// What chip `index` says: its label, its estimate, and whether it's
    /// cut or left out.
    pub fn chip_text(&self, index: usize) -> Option<String> {
        self.chips().get(index).map(chip_text)
    }

    /// The host's items the user hasn't taken off nor attached themselves,
    /// then the user's read ones.
    fn chip_items(&self) -> Vec<ContextItem> {
        let attached = self.attachments();
        let mut items: Vec<ContextItem> = (self.context.iter())
            .filter(|item| !self.dismissed.contains(&discriminant(&item.kind)))
            .filter(|item| !attached.iter().any(|mine| covers(mine, item)))
            .filter(|item| !self.removed.iter().any(|mine| covers(mine, item)))
            .cloned()
            .collect();
        items.extend(attached);
        items
    }

    /// Takes chip `index` off, as its remove button does: one of the
    /// user's goes, and with it until the next send the host's it stands
    /// for, gathered now or later; one of the host's goes with its kind
    /// until the next send.
    pub fn remove_chip(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(chip) = self.chips().into_iter().nth(index) else {
            return;
        };
        let items = self.chip_items();
        let hosts = items.len() - self.attachments().len();
        if chip.index < hosts {
            self.dismissed.insert(discriminant(&items[chip.index].kind));
        } else {
            let mine = chip.index - hosts;
            let at = (self.attachments.iter().enumerate())
                .filter(|(_, slot)| slot.ready().is_some())
                .nth(mine)
                .map(|(at, _)| at);
            if let Some(at) = at {
                self.attachments.remove(at);
            }
            self.removed.push(items[chip.index].clone());
        }
        cx.notify();
    }

    /// Takes off the attachment still being read under chip
    /// `chat-chip-reading-{index}`: as for one read, the host's it stands
    /// for stay off with it until the next send.
    fn remove_reading(&mut self, index: usize, cx: &mut Context<Self>) {
        let at = (self.attachments.iter().enumerate())
            .filter(|(_, slot)| slot.ready().is_none())
            .nth(index)
            .map(|(at, _)| at);
        let Some(at) = at else {
            return;
        };
        if let Slot::Reading { kind, label, .. } = self.attachments.remove(at) {
            let text = String::new();
            self.removed.push(ContextItem { kind, label, text });
        }
        cx.notify();
    }

    /// What the user took off the next message, to give a replacement view
    /// ([`ChatView::set_context_choices`]).
    pub fn context_choices(&self) -> ContextChoices {
        ContextChoices {
            dismissed: self.dismissed.clone(),
            removed: self.removed.clone(),
        }
    }

    /// Takes off what `choices` (another view's) had taken off.
    pub fn set_context_choices(&mut self, choices: ContextChoices, cx: &mut Context<Self>) {
        (self.dismissed, self.removed) = (choices.dismissed, choices.removed);
        cx.notify();
    }

    /// Takes off everything the user attached, read or being read, as
    /// when what they were read under no longer stands; and what earlier
    /// turns were sent with, which Edit and Remove Attachments then don't
    /// bring back.
    pub fn clear_attachments(&mut self, cx: &mut Context<Self>) {
        self.attachments.clear();
        self.attached.clear();
        cx.notify();
    }

    /// Sets the authorization generation, which the host changes whenever
    /// the root, its trust or the `buffer.read` grant does. A Retry sends
    /// no context a turn was sent with under another one.
    pub fn set_authorization(&mut self, generation: u64) {
        self.authorization = generation;
    }

    /// Shows or hides the first-run notice.
    pub fn set_notice(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.notice = shown;
        cx.notify();
    }

    /// The composer, for the host to apply the editor's settings to.
    pub fn composer(&self) -> &Entity<EditorView> {
        &self.composer
    }

    /// The composer's text.
    pub fn composer_text(&self, cx: &App) -> String {
        self.composer.read(cx).model().text().to_string()
    }

    /// Replaces the composer's text with `text`, as an undo step of its own.
    pub fn set_composer_text(&mut self, text: &str, cx: &mut App) {
        self.composer.update(cx, |composer, cx| {
            let len = composer.model().text().len();
            let mut buffer = composer.model_mut().buffer_mut();
            buffer.with_transaction_aside(|buffer| buffer.edit([(0..len, text)], Origin::User));
            drop(buffer);
            cx.notify();
        });
        // Not typed.
        self.composer_edits.drain();
    }

    /// After the composer changed: an `@` typed at the start of a word,
    /// over a selection or not, asks the host for a file to attach, and is
    /// taken back out within the edit that typed it, so undo neither brings
    /// it back nor asks again. Undo and redo aren't typing.
    fn composer_edited(&mut self, cx: &mut Context<Self>) {
        let Some(BufferEvent::Edited {
            transaction,
            kind: EditKind::Edit,
            edits,
            text,
            ..
        }) = self.composer_edits.drain().pop()
        else {
            return;
        };
        let [edit] = &edits[..] else {
            return;
        };
        let at = edit.new.start;
        if edit.new.len() != 1 || !text.range_eq(edit.new.clone(), "@") || !word_start(&text, at) {
            return;
        }
        let removed = self.composer.update(cx, |composer, cx| {
            let mut buffer = composer.model_mut().buffer_mut();
            // Only if it's still there: the last edit was this one.
            let removed = buffer.text().range_eq(at..at + 1, "@")
                && buffer.edit_in(transaction, [(at..at + 1, "")]).is_ok();
            drop(buffer);
            cx.notify();
            removed
        });
        self.composer_edits.drain();
        if removed {
            cx.emit(ChatViewEvent::AttachFileRequested);
        }
    }

    /// The `(turn, block)` of the reply code block whose header is pinned
    /// over the transcript's top, as last drawn: one whose top is scrolled
    /// above the transcript's and of which at least a header's height is
    /// still in view.
    pub fn pinned_code_block(&self) -> Option<(usize, usize)> {
        self.pinned.map(|span| (span.turn, span.block))
    }

    /// Sets what came of applying code block `block` of turn `turn`'s
    /// reply, which its header shows, or clears it.
    pub fn set_block_state(
        &mut self,
        turn: usize,
        block: usize,
        state: Option<BlockState>,
        cx: &mut Context<Self>,
    ) {
        let changed = match state {
            Some(state) => self.block_states.insert((turn, block), state.clone()) != Some(state),
            None => self.block_states.remove(&(turn, block)).is_some(),
        };
        if changed {
            cx.notify();
        }
    }

    /// What came of applying code block `block` of turn `turn`'s reply, as
    /// the host last set it.
    pub fn block_state(&self, turn: usize, block: usize) -> Option<&BlockState> {
        self.block_states.get(&(turn, block))
    }

    /// Whether a turn is under way: its reply streaming in, or its calls
    /// waiting for the host's results.
    pub fn is_streaming(&self) -> bool {
        self.stream.is_some() || self.conversation.streaming_turn().is_some()
    }

    /// Whether turn `index`'s thinking is open.
    pub fn thinking_open(&self, index: usize) -> bool {
        self.thinking_open.contains(&index)
    }

    /// Opens or closes turn `index`'s thinking, as clicking its toggle does.
    pub fn set_thinking_open(&mut self, index: usize, open: bool, cx: &mut Context<Self>) {
        if open {
            self.thinking_open.insert(index);
        } else {
            self.thinking_open.remove(&index);
        }
        cx.notify();
    }

    /// What turn `index` shows.
    pub fn turn_display(&self, index: usize) -> Option<TurnDisplay> {
        let turn = self.conversation.turns.get(index)?;
        let thinking = turn.thinking();
        // Against what the turn asked for, not what the next turn will.
        let asked = self.conversation.asked_model(turn);
        let answered_by = serving_model(turn).filter(|model| *model != asked);
        Some(TurnDisplay {
            question: question_of(turn),
            attachments: turn.attachments.iter().map(|a| a.label.clone()).collect(),
            thinking: (self.conversation.show_thinking && !thinking.is_empty()).then_some(thinking),
            reply: turn.text(),
            answered_by: answered_by.map(str::to_owned),
            banner: self.banner(index, turn),
        })
    }

    /// Whether turn `index` was sent from this view's composer, with the
    /// chips it showed then: by `chat.send`, from a key, a command or the
    /// Send button. Recorded as the turn is made; `false` for a retry, and
    /// for a turn the view didn't make, such as one read back from disk.
    pub fn was_sent(&self, index: usize) -> bool {
        self.origins.get(&index) == Some(&TurnOrigin::Sent)
    }

    /// The turn that turn `index` sent again, if a Retry made it, from a
    /// key, a command or the banner's button. Recorded as the turn is made.
    pub fn retry_of(&self, index: usize) -> Option<usize> {
        match self.origins.get(&index)? {
            TurnOrigin::Retry(of) => Some(*of),
            TurnOrigin::Sent => None,
        }
    }

    /// Code block `block` of turn `index`'s reply, as its header shows it:
    /// blocks are counted in document order, those in lists and quotes
    /// too, as [`ChatViewEvent::ApplyBlock`] counts them.
    pub fn code_block(&self, index: usize, block: usize) -> Option<CodeBlock> {
        let turn = self.conversation.turns.get(index)?;
        reply::code_blocks(&fe_markdown::parse(&turn.text()))
            .into_iter()
            .nth(block)
    }

    /// How many times the view has parsed a reply or a thinking summary
    /// as Markdown: at most once a frame for the turn streaming, since it
    /// parses as it draws, and never again for a turn whose text hasn't
    /// changed.
    pub fn parses(&self) -> usize {
        self.documents.parses()
    }

    /// The footer's meter, from the last reply's prompt size: `<n>k of 1M
    /// tokens`, and a nudge to start again past 80 %. `None` before any
    /// reply reported its usage.
    pub fn meter(&self) -> Option<String> {
        let usage = self
            .conversation
            .turns
            .iter()
            .rev()
            .find_map(|turn| turn.usage)?;
        let total = usage.total_input();
        let thousands = total.div_ceil(1000);
        let meter = if total * 5 >= CONTEXT_WINDOW * 4 {
            tr!("chat-view-meter-long", thousands = thousands)
        } else {
            tr!("chat-view-meter", thousands = thousands)
        };
        Some(meter.to_string())
    }

    /// The record's § 14 banner for turn `index`. Retry and Edit are offered
    /// on the last turn only, since they send it again.
    fn banner(&self, index: usize, turn: &Turn) -> Option<Banner> {
        let last = index + 1 == self.conversation.turns.len();
        let only_last = |action: BannerAction| last.then_some(action);
        let banner = |text: String, action, error| Banner {
            text,
            action,
            error,
        };
        match &turn.state {
            TurnState::Streaming | TurnState::Stopped => None,
            TurnState::Done if turn.cut_off() => Some(banner(
                tr!("chat-view-banner-cut-off").to_string(),
                None,
                false,
            )),
            TurnState::Done => None,
            TurnState::Refused => {
                let category = (turn.stop_details.as_ref())
                    .and_then(|details| details.get("category"))
                    .and_then(|category| category.as_str());
                let text = match category {
                    Some(category) => {
                        tr!("chat-view-banner-declined-category", category = category).to_string()
                    }
                    None => tr!("chat-view-banner-declined").to_string(),
                };
                Some(banner(text, only_last(BannerAction::Edit), false))
            }
            TurnState::Failed(error) => {
                let (text, action) = Self::failure(error, self.conversation.asked_model(turn));
                // A hosted turn's failure is the host's to act on.
                let action = action.filter(|action| {
                    !self.hosted
                        && (last
                            || matches!(action, BannerAction::SetKey | BannerAction::OpenSettings))
                });
                let text = if self.hosted {
                    error.message.clone()
                } else {
                    text
                };
                Some(banner(text, action, true))
            }
        }
    }

    /// A failure's line and action, by its kind (the record's § 14), for a
    /// turn that asked for `model`.
    fn failure(error: &ProviderError, model: &str) -> (String, Option<BannerAction>) {
        let message = error.message.clone();
        match error.kind {
            ErrorKind::Auth => (
                tr!("chat-view-banner-auth").to_string(),
                Some(BannerAction::SetKey),
            ),
            ErrorKind::Billing | ErrorKind::Permission => (message, None),
            ErrorKind::NotFound => (
                tr!("chat-view-banner-not-found", model = model).to_string(),
                Some(BannerAction::OpenSettings),
            ),
            ErrorKind::TooLarge => (
                tr!("chat-view-banner-too-large").to_string(),
                Some(BannerAction::RemoveAttachments),
            ),
            ErrorKind::InvalidRequest => (message, Some(BannerAction::Edit)),
            ErrorKind::Network
            | ErrorKind::RateLimited
            | ErrorKind::Overloaded
            | ErrorKind::Server => (message, Some(BannerAction::Retry)),
            ErrorKind::Stream => (
                // The early end is stored as its key, so it resolves now.
                if message == REPLY_ENDED_EARLY {
                    tr!(
                        "chat-view-banner-interrupted",
                        message = tr!(REPLY_ENDED_EARLY)
                    )
                } else {
                    tr!("chat-view-banner-interrupted", message = message)
                }
                .to_string(),
                Some(BannerAction::Retry),
            ),
        }
    }

    /// The settings this view's requests are built with.
    fn settings(&self) -> ChatSettings {
        ChatSettings {
            model: self.conversation.model.clone(),
            effort: self.conversation.effort,
            show_thinking: self.conversation.show_thinking,
            max_tokens: self.options.max_tokens,
            effort_message_models: self.effort_message_models,
        }
    }

    /// Begins a turn of `user_content`, made as `origin` says, and streams
    /// its reply.
    fn start_turn(
        &mut self,
        origin: TurnOrigin,
        user_content: Vec<Value>,
        attachments: Vec<Attachment>,
        cx: &mut Cx<Self>,
    ) {
        if self.provider.is_none() {
            return;
        }
        let settings = self.settings();
        let request = build_request(&self.conversation, user_content.clone(), &settings);
        self.origins.insert(self.conversation.turns.len(), origin);
        // Its rounds, a resend or a Retry of a later one included, go with
        // the settings its first request was built with.
        (self.conversation).begin_turn_with(user_content, attachments, &settings);
        self.stream(request, cx);
    }

    /// Streams the last turn's next round, or the same round again, as
    /// [`round_request`] builds it.
    fn stream_round(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings();
        if let Some(request) = round_request(&mut self.conversation, &settings) {
            self.stream(request, cx);
        }
    }

    /// Streams `request`'s reply into the streaming turn.
    fn stream(&mut self, request: ChatRequest, cx: &mut Context<Self>) {
        let Some(provider) = self.provider.clone() else {
            return;
        };
        // The request is made and its stream polled on the background
        // executor, as connecting and checking certificates can block, and
        // the events come back over a channel. Dropping the task below
        // drops this one, and with it the stream, which cancels.
        let (sender, mut events) = futures::channel::mpsc::unbounded();
        let pump = cx.background_spawn(async move {
            let mut stream = provider.stream(request);
            while let Some(event) = stream.next().await {
                if sender.unbounded_send(event).is_err() {
                    break;
                }
            }
        });
        self.tail = Tail::Jump;
        self.stream = Some(cx.spawn(async move |this, cx| {
            let pump = pump;
            while let Some(event) = events.next().await {
                let streaming = this.update(cx, |this, cx| {
                    this.conversation.apply(event);
                    cx.notify();
                    this.conversation.streaming_turn().is_some()
                });
                match streaming {
                    Ok(true) => {}
                    Ok(false) => break,
                    // The view is gone.
                    Err(_) => return,
                }
            }
            drop(pump);
            this.update(cx, |this, cx| this.stream_ended(cx)).ok();
        }));
        cx.notify();
    }

    /// The reply's stream ended. A reply dropped for invalid tool input is
    /// asked for again; one whose calls wait goes to the host; else a turn
    /// still streaming was cut off.
    fn stream_ended(&mut self, cx: &mut Context<Self>) {
        self.stream = None;
        if self.conversation.needs_resend() {
            self.stream_round(cx);
            return;
        }
        if !self.conversation.pending_calls().is_empty() {
            let turn = self.conversation.turns.len() - 1;
            cx.emit(ChatViewEvent::ToolCallsWaiting { turn });
            cx.notify();
            return;
        }
        // A stream that ends without saying how was cut off.
        let error = ProviderError::new(ErrorKind::Stream, REPLY_ENDED_EARLY.to_owned());
        self.conversation.apply(ChatEvent::Failed(error));
        self.end_turn(cx);
    }

    /// Declares the chat's tools and task budget, as
    /// [`Conversation::set_tools`] does: only before its first send, and
    /// never in a hosted view. Whether they were set.
    pub fn set_tools(&mut self, tools: Vec<ToolSpec>, task_budget: u32) -> bool {
        // A hosted chat's agent has its own tools.
        !self.hosted && self.conversation.set_tools(tools, task_budget)
    }

    /// Adds a call's result to the streaming turn's round, as
    /// [`Conversation::add_result`] does. Whether it was added: false for
    /// a call no round waits on.
    pub fn add_tool_result(&mut self, result: ToolResult, cx: &mut Context<Self>) -> bool {
        let added = self.conversation.add_result(result);
        if added {
            cx.notify();
        }
        added
    }

    /// Commits the round, every call answered, and streams the next one
    /// ([`Conversation::next_round`]). False, and nothing done, while a
    /// call has no result, a reply streams, or there is no provider.
    pub fn next_round(&mut self, cx: &mut Context<Self>) -> bool {
        if self.stream.is_some() || self.provider.is_none() || !self.conversation.next_round() {
            return false;
        }
        self.stream_round(cx);
        true
    }

    /// Ends the streaming turn whose calls wait without another round,
    /// each call without a result answered as not run for `why`
    /// ([`Conversation::end_round`]); its prompts close unanswered. At the
    /// round or time limit, [`ChatView::continue_turn`] goes on with it.
    /// Whether a turn was ended.
    pub fn end_round(&mut self, why: NotRun, cx: &mut Context<Self>) -> bool {
        if self.stream.is_some() || !self.conversation.end_round(why) {
            return false;
        }
        self.withdraw_prompts(cx);
        self.end_turn(cx);
        true
    }

    /// Withdraws the chat's tools, as when the folder's trust was withdrawn
    /// or its root changed ([`Conversation::withdraw_tools`]): a reply
    /// streaming is dropped, the prompts waiting close unanswered, and a
    /// turn under way ends stopped. The next turn sent carries the
    /// `tool_removal` message.
    pub fn withdraw_tools(&mut self, cx: &mut Context<Self>) {
        let busy = self.is_streaming();
        self.stream = None;
        self.withdraw_prompts(cx);
        self.conversation.withdraw_tools();
        if busy {
            self.end_turn(cx);
        }
        cx.notify();
    }

    /// Goes on with the last turn, which ended with its result message
    /// last at the round or time limit: Continue sends that message
    /// ([`Conversation::resume`]). Whether it went on.
    pub fn continue_turn(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_streaming() || self.provider.is_none() || !self.conversation.resume() {
            return false;
        }
        self.stream_round(cx);
        true
    }

    /// Whether the last turn can go on with [`ChatView::continue_turn`]: it
    /// ended with its result message last, at the round or time limit.
    pub fn can_continue(&self) -> bool {
        let Some(turn) = self.conversation.turns.last() else {
            return false;
        };
        !self.is_streaming()
            && !self.conversation.tools_withdrawn
            && turn.state == TurnState::Done
            && !turn.rounds.is_empty()
            && turn.reply.is_empty()
    }

    /// Takes the prompts waiting away unanswered.
    fn withdraw_prompts(&mut self, cx: &mut Context<Self>) {
        for (turn, tool) in self.waiting_permissions() {
            self.withdraw_permission(turn, &tool, cx);
        }
    }

    /// Stops the turn as the composer's Stop button does, for a host's own
    /// Stop: closes every permission prompt waiting as refused and stops
    /// the reply streaming in, keeping what came. [`ChatView::stop_reply`],
    /// Escape's, denies only the first prompt.
    pub fn stop_turn(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
    }

    /// Stop: closes the permission prompts waiting as refused, and stops
    /// the reply streaming in, keeping what came.
    fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.waiting_permissions().is_empty() {
            self.close_permissions(cx);
        }
        if !self.is_streaming() {
            return;
        }
        self.stream = None;
        self.conversation.stop();
        self.end_turn(cx);
    }

    fn end_turn(&mut self, cx: &mut Context<Self>) {
        cx.emit(ChatViewEvent::TurnFinished);
        cx.notify();
    }

    fn run_banner_action(&mut self, action: BannerAction, index: usize, cx: &mut Cx<Self>) {
        match action {
            BannerAction::SetKey => cx.emit(ChatViewEvent::SetKeyRequested),
            BannerAction::OpenSettings => cx.emit(ChatViewEvent::SettingsRequested),
            BannerAction::Retry => self.retry_turn(cx),
            BannerAction::Edit | BannerAction::RemoveAttachments => {
                let Some(turn) = self.conversation.turns.get(index) else {
                    return;
                };
                let question = question_of(turn);
                let items = items_of(turn);
                // Only what the user attached comes back: what the host
                // gathered is gathered again, if it still may be. Unknown
                // for a turn this view didn't send, so none.
                let mine = self.attached.get(&index).cloned().unwrap_or_default();
                self.set_composer_text(&question, cx.cx);
                for (item, mine) in items.into_iter().zip(mine) {
                    let gathered = self.context.iter().any(|host| covers(&item, host));
                    if mine && !gathered && !self.attachments().contains(&item) {
                        self.attachments.push(Slot::Ready(item));
                    }
                }
                cx.notify();
                let focus = self.composer.focus_handle(cx.cx);
                cx.window.focus(&focus, cx.cx);
            }
        }
    }

    /// Follows the tail while a reply streams, unless the user scrolled
    /// up, through the frame that draws how it ended.
    fn follow_tail(&mut self) {
        match self.tail {
            Tail::Off => return,
            Tail::Jump => self.scroll.scroll_to_bottom(),
            Tail::Follow => {
                // Where the last frame left it: the user scrolled away, or
                // it's still at the bottom it was scrolled to.
                let (offset, max) = (self.scroll.offset().y, self.scroll.max_offset().y);
                if -offset < max - px(TAIL_SLACK) {
                    self.tail = Tail::Off;
                    return;
                }
                self.scroll.scroll_to_bottom();
            }
        }
        self.tail = if self.is_streaming() {
            Tail::Follow
        } else {
            Tail::Off
        };
    }

    fn render_turn(&mut self, index: usize, ui: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let Some(shown) = self.turn_display(index) else {
            return div().into_any_element();
        };
        let streaming = self.conversation.turns[index].state == TurnState::Streaming;
        let chips = shown
            .attachments
            .iter()
            .map(|label| chip(label.clone(), ui).into_any_element());
        let user = v_flex()
            .gap_1()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(ui.row_selected_inactive)
            .text_color(ui.tab_active_text)
            .when(!shown.attachments.is_empty(), |user| {
                user.child(h_flex().flex_wrap().gap_1().children(chips))
            })
            .child(shown.question.clone());
        let style = reply::reply_style(self.composer.read(cx).theme(), ui);
        let thinking = shown.thinking.clone().map(|text| {
            let open = self.thinking_open(index);
            let document = open.then(|| self.documents.thinking(index, &text, !streaming));
            let toggle = cx.listener(move |this, _, _, cx| {
                if !this.thinking_open.remove(&index) {
                    this.thinking_open.insert(index);
                }
                cx.notify();
            });
            v_flex()
                .gap_1()
                .child(
                    div()
                        .id(("chat-thinking", index))
                        .debug_selector(move || format!("chat-thinking-{index}"))
                        .cursor_pointer()
                        .text_color(ui.muted_text)
                        .child(if open {
                            tr!("chat-view-thinking-open")
                        } else {
                            tr!("chat-view-thinking-closed")
                        })
                        .on_click(toggle),
                )
                .children(document.map(|document| {
                    let style = reply::thinking_style(&style);
                    // Its own id scope, as the reply's: each document numbers
                    // its texts and code blocks from 0.
                    div()
                        .id(("chat-thinking-text", index))
                        .debug_selector(move || format!("chat-thinking-text-{index}"))
                        .pl_3()
                        .border_l_1()
                        .border_color(ui.border)
                        .child(reply::thinking_element(&document, &style, cx.weak_entity()))
                }))
        });
        let tools = self.render_tools(index, ui, cx);
        let reply = if shown.reply.is_empty() && streaming {
            div().text_color(ui.text).child("…").into_any_element()
        } else {
            let document = self.documents.reply(index, &shown.reply, !streaming);
            let view = cx.weak_entity();
            let spans = self.code_spans.clone();
            let tints = reply::DiffTints::new(self.composer.read(cx).theme());
            let states = (self.block_states.iter())
                .filter(|((turn, _), _)| *turn == index)
                .map(|(&(_, block), state)| (block, state.clone()))
                .collect();
            reply::reply_element(
                index,
                &document,
                &style,
                streaming,
                !self.hosted,
                *ui,
                tints,
                view,
                spans,
                states,
            )
        };
        let answered_by = shown.answered_by.clone().map(|model| {
            div()
                .debug_selector(move || format!("chat-answered-by-{index}"))
                .text_color(ui.muted_text)
                .child(tr!("chat-view-answered-by", model = model.as_str()))
        });
        let banner = shown
            .banner
            .clone()
            .map(|banner| self.render_banner(index, banner, ui, cx));
        // A hosted chat's changes are its agent's, reviewed where it made
        // them: its replies' code blocks aren't the API chat's to review.
        let review = if streaming || self.hosted || shown.reply.is_empty() {
            None
        } else {
            let document = self.documents.reply(index, &shown.reply, true);
            let files = reply::path_blocks(&document);
            (files >= 2).then(|| {
                let ask = cx.listener(move |_, _, _, cx| {
                    cx.emit(ChatViewEvent::ReviewChanges { turn: index })
                });
                h_flex().child(
                    Button::new(
                        ("chat-review-changes", index),
                        text!("chat-view-review-changes", files = files),
                    )
                    .small()
                    .debug_selector(move || format!("chat-review-changes-{index}"))
                    .on_click(ask),
                )
            })
        };
        v_flex()
            .debug_selector(move || format!("chat-turn-{index}"))
            .gap_2()
            .child(user)
            .children(thinking)
            .children(tools)
            .child(
                // Its own id scope: every document numbers its texts and code
                // blocks from 0, and their click and scroll state is kept by
                // id.
                div()
                    .id(("chat-reply", index))
                    .debug_selector(move || format!("chat-reply-{index}"))
                    .text_color(ui.text)
                    .child(reply),
            )
            .children(review)
            .children(answered_by)
            .children(banner)
            .into_any_element()
    }

    /// A copy of the pinned code block's header, over the transcript's top
    /// and as wide as its block. The text under it takes no clicks, but a
    /// wheel over it scrolls the transcript.
    fn render_pinned(&mut self, ui: &UiTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let span = self.pinned?;
        let turn = self.conversation.turns.get(span.turn)?;
        let streaming = turn.state == TurnState::Streaming;
        let document = self.documents.reply(span.turn, &turn.text(), !streaming);
        let block = reply::code_blocks(&document).into_iter().nth(span.block)?;
        let style = reply::reply_style(self.composer.read(cx).theme(), ui);
        let view = cx.weak_entity();
        let header = reply::code_header(
            span.turn,
            span.block,
            block,
            self.block_states.get(&(span.turn, span.block)),
            streaming,
            !self.hosted,
            ui,
            view,
            HeaderAt::Pinned,
        );
        let pinned = div()
            .absolute()
            .top_0()
            .left(span.left)
            .w(span.width)
            .rounded_b(px(4.))
            .bg(style.code_background)
            // As the reply's document element draws its headers.
            .text_color(ui.text)
            .text_size(style.text_size)
            .line_height(relative(style.line_height))
            .block_mouse_except_scroll()
            .child(header);
        Some(pinned.into_any_element())
    }

    fn render_banner(
        &self,
        index: usize,
        banner: Banner,
        ui: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let color = if banner.error {
            ui.error_text
        } else {
            ui.muted_text
        };
        let button = banner.action.map(|action| {
            let run = cx.listener(move |this, _, window, cx| {
                kiln::with_cx(window, cx, |cx| this.run_banner_action(action, index, cx));
            });
            Button::new(("chat-banner-action", index), action.label())
                .small()
                .debug_selector(move || format!("chat-banner-action-{index}"))
                .on_click(run)
        });
        h_flex()
            .debug_selector(move || format!("chat-banner-{index}"))
            .gap_2()
            .items_center()
            .text_color(color)
            .child(div().flex_1().min_w_0().child(banner.text))
            .children(button)
            .into_any_element()
    }

    fn render_composer(&self, ui: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let editor = self.composer.read(cx);
        let theme = editor.theme();
        let line_height = (theme.font_size * theme.line_height).round();
        let rows = editor.model().display().row_count().clamp(1, COMPOSER_ROWS);
        let height = line_height * rows as f32 + px(2.);
        let empty = editor.model().text().to_string().trim().is_empty();
        let no_key = self.locked();
        // A prompt waiting keeps the turn waiting, and Stop closes it.
        let button = if let Some(block) = &self.blocked
            && !self.is_streaming()
        {
            let actions = block.actions.iter().enumerate().map(|(action, label)| {
                let press =
                    cx.listener(move |this, _, _, cx| this.press_blocked_action(action, cx));
                let id = verbatim!("chat-blocked-action");
                Button::new((id, action), label.clone())
                    .small()
                    .debug_selector(move || format!("{id}-{action}"))
                    .on_click(press)
                    .into_any_element()
            });
            h_flex().gap_1().children(actions).into_any_element()
        } else if self.is_streaming() || !self.waiting_permissions().is_empty() {
            let stop = cx.listener(|this, _, _, cx| this.stop(cx));
            Button::new("chat-stop", text!("chat-view-stop"))
                .small()
                .debug_selector(|| "chat-stop".into())
                .on_click(stop)
                .into_any_element()
        } else {
            let send = cx.listener(|this, _, window, cx| {
                kiln::with_cx(window, cx, |cx| this.send_message(cx));
            });
            Button::new("chat-send", text!("chat-view-send"))
                .small()
                .primary()
                .disabled(no_key || empty || self.reading() || self.setup_shown())
                .debug_selector(|| "chat-send".into())
                .on_click(send)
                .into_any_element()
        };
        let attach = cx.listener(|_, _, _, cx| cx.emit(ChatViewEvent::AttachFileRequested));
        let attach = Button::new("chat-attach", Text::verbatim("@"))
            .small()
            .disabled(no_key)
            .debug_selector(|| "chat-attach".into())
            .on_click(attach);
        h_flex()
            .gap_2()
            .items_end()
            .child(attach)
            .child(
                div()
                    .key_context(COMPOSER_CONTEXT)
                    .debug_selector(|| "chat-composer".into())
                    .flex_1()
                    .min_w_0()
                    .h(height)
                    .border_1()
                    .border_color(ui.border)
                    .rounded_md()
                    .overflow_hidden()
                    .when(no_key, |composer| composer.opacity(0.6))
                    .child(self.composer.clone())
                    .child(rewrap_check(&self.composer, rows, cx)),
            )
            .child(button)
            .into_any_element()
    }

    fn render_attachments(&self, ui: &UiTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chips = self.chips();
        let reading: Vec<String> = (self.attachments.iter())
            .filter_map(|slot| match slot {
                Slot::Reading { label, .. } => Some(label.clone()),
                Slot::Ready(_) => None,
            })
            .collect();
        if chips.is_empty() && reading.is_empty() {
            return None;
        }
        let reading = reading.into_iter().enumerate().map(|(index, label)| {
            let remove = cx.listener(move |this, _, _, cx| this.remove_reading(index, cx));
            h_flex()
                .debug_selector(move || format!("chat-chip-reading-{index}"))
                .gap_1()
                .items_center()
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(ui.border)
                .text_color(ui.muted_text)
                .child(tr!("chat-view-chip-reading", label = label.as_str()))
                .child(
                    div()
                        .id(("chat-chip-reading-remove", index))
                        .debug_selector(move || format!("chat-chip-reading-remove-{index}"))
                        .cursor_pointer()
                        .text_color(ui.muted_text)
                        .child("×")
                        .on_click(remove),
                )
                .into_any_element()
        });
        let chips = chips.iter().enumerate().map(|(index, chip)| {
            let remove = cx.listener(move |this, _, _, cx| this.remove_chip(index, cx));
            let color = match chip.fit {
                Fit::Whole => ui.text,
                Fit::Truncated { .. } | Fit::Dropped => ui.muted_text,
            };
            h_flex()
                .debug_selector(move || format!("chat-chip-{index}"))
                .gap_1()
                .items_center()
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(ui.border)
                .text_color(color)
                .child(chip_text(chip))
                .child(
                    div()
                        .id(("chat-chip-remove", index))
                        .debug_selector(move || format!("chat-chip-remove-{index}"))
                        .cursor_pointer()
                        .text_color(ui.muted_text)
                        .child("×")
                        .on_click(remove),
                )
                .into_any_element()
        });
        Some(
            h_flex()
                .debug_selector(|| "chat-attachments".into())
                .flex_wrap()
                .gap_1()
                .children(chips)
                .children(reading)
                .into_any_element(),
        )
    }

    fn render_notice(&self, ui: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let dismiss = cx.listener(|this, _, _, cx| {
            this.notice = false;
            cx.emit(ChatViewEvent::NoticeDismissed);
            cx.notify();
        });
        let mut lines = vec![tr!("chat-view-notice-privacy")];
        if self.options.fallbacks {
            lines.push(tr!("chat-view-notice-fallback"));
        }
        lines.push(tr!("chat-view-notice-storage"));
        v_flex()
            .debug_selector(|| "chat-notice".into())
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(ui.border)
            .text_color(ui.text)
            .children(lines.into_iter().map(|line| div().child(line)))
            .child(
                h_flex().justify_end().child(
                    Button::new("chat-notice-dismiss", text!("chat-view-notice-dismiss"))
                        .small()
                        .debug_selector(|| "chat-notice-dismiss".into())
                        .on_click(dismiss),
                ),
            )
            .into_any_element()
    }

    /// Over a chat with turns whose key went: what the chooser says with
    /// no rows, as a bar.
    fn render_no_key(&self, ui: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .debug_selector(|| SETUP_SELECTOR.into())
            .gap_2()
            .p_3()
            .items_center()
            .text_color(ui.text)
            .child(tr!("chat-view-no-key"))
            .child(set_key_button(cx))
            .into_any_element()
    }
}

impl ChatView {
    /// Asks the host for the key, ending a chooser the user asked for.
    pub(crate) fn request_key(&mut self, cx: &mut Context<Self>) {
        self.close_setup(cx);
        cx.emit(ChatViewEvent::SetKeyRequested);
    }
}

/// The Set API Key button, which asks the host for the key: the no-key
/// state's, and the chooser's API key row's.
pub(crate) fn set_key_button(cx: &mut Context<ChatView>) -> impl IntoElement + use<> {
    let set_key = cx.listener(|this, _, _, cx| this.request_key(cx));
    Button::new("chat-set-key", text!("chat-view-action-set-key"))
        .small()
        .primary()
        .debug_selector(|| "chat-set-key".into())
        .on_click(set_key)
}

impl Render for ChatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = ui_theme(cx);
        self.follow_tail();
        let mut turns: Vec<AnyElement> = Vec::new();
        for index in 0..self.conversation.turns.len() {
            turns.push(self.render_turn(index, &ui, cx));
        }
        let transcript = ScrollArea::new("chat-transcript")
            .track_scroll(&self.scroll)
            .debug_selector(|| "chat-transcript".into())
            .flex_1()
            .min_h_0()
            .child(v_flex().p_3().gap_4().children(turns));
        self.pinned = self.code_spans.pinned(self.scroll.offset().y);
        let pinned = self.render_pinned(&ui, cx);
        let transcript = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            // The pinned header with it.
            .overflow_hidden()
            .child(transcript)
            .children(pinned)
            .child(pin_check(&self.code_spans, self.pinned, cx));
        let meter = self.meter().map(|meter| {
            div()
                .debug_selector(|| "chat-meter".into())
                .text_color(ui.muted_text)
                .child(SharedString::from(meter))
        });
        let notice = self.notice.then(|| self.render_notice(&ui, cx));
        // The chooser takes the empty transcript's place; a chat with turns
        // and no key says so over them.
        let setup = self.setup_shown();
        let no_key = (!setup && self.provider.is_none() && !self.hosted)
            .then(|| self.render_no_key(&ui, cx));
        let transcript =
            if let Some(steps) = self.steps.clone().filter(|_| self.setup_steps_shown()) {
                self.render_steps(&steps, &ui, cx)
            } else if setup {
                self.render_setup(&ui, cx)
            } else {
                transcript.into_any_element()
            };
        let block_step = (self.block_step.clone())
            .filter(|_| self.blocked.is_some())
            .map(|step| self.render_step_link(StepAt::Block, &step, &ui, cx));
        let blocked = self.blocked.as_ref().map(|block| {
            v_flex()
                .debug_selector(|| "chat-blocked".into())
                .gap_1()
                .text_color(ui.text)
                .child(div().child(SharedString::from(block.text.clone())))
                .children(block.details.as_ref().map(|details| {
                    div()
                        .debug_selector(|| "chat-blocked-details".into())
                        .text_color(ui.muted_text)
                        .child(SharedString::from(details.clone()))
                }))
                .children(block_step)
        });
        let attachments = self.render_attachments(&ui, cx);
        let composer = self.render_composer(&ui, cx);
        let root = v_flex()
            .size_full()
            .bg(ui.panel_background)
            .text_color(ui.text)
            .children(notice)
            .children(no_key)
            .child(transcript)
            .child(
                v_flex()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(ui.border)
                    .children(blocked)
                    .children(attachments)
                    .child(composer)
                    .children(meter),
            );
        <Self as ViewCommands>::attach(root, cx)
    }
}

impl Focusable for ChatView {
    /// The composer's: focusing the view puts the caret in it.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.composer.focus_handle(cx)
    }
}

/// An empty element after the composer's editor that asks for another
/// frame when the editor, laid out at this frame's width, wraps to a row
/// count other than the `rows` its height was made for: a narrower or
/// wider panel rewraps it in prepaint, after this view rendered.
fn rewrap_check(
    composer: &Entity<EditorView>,
    rows: u32,
    cx: &mut Context<ChatView>,
) -> impl IntoElement {
    let (composer, chat) = (composer.downgrade(), cx.weak_entity());
    canvas(
        move |_, window, cx| {
            let now = (composer.upgrade())
                .map(|composer| composer.read(cx).model().display().row_count())
                .map(|now| now.clamp(1, COMPOSER_ROWS));
            if now.is_some_and(|now| now != rows) {
                let chat = chat.clone();
                window.defer(cx, move |_, cx| {
                    chat.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// An empty element after the transcript that, once its code blocks are
/// drawn, makes them the ones the next frame pins a header by, and asks for
/// that frame now if, as drawn and scrolled, a header other than `pinned`,
/// the one this frame drew, should be: the replies reflowed or the
/// transcript followed its tail after this view rendered.
fn pin_check(
    spans: &CodeSpans,
    pinned: Option<CodeSpan>,
    cx: &mut Context<ChatView>,
) -> impl IntoElement {
    let (spans, chat) = (spans.clone(), cx.weak_entity());
    // What the copy draws: which header, and where across.
    let drawn = |span: Option<CodeSpan>| span.map(|s| (s.turn, s.block, s.left, s.width));
    canvas(
        move |_, window, cx| {
            if drawn(spans.commit()) != drawn(pinned) {
                let chat = chat.clone();
                window.defer(cx, move |_, cx| {
                    chat.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// Whether the transcript follows the reply's tail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tail {
    Off,
    /// A turn began: to the bottom, wherever the user had scrolled.
    Jump,
    /// At the bottom while the reply grows, until the user scrolls up.
    Follow,
}

/// The model serving `turn`'s reply: the last `fallback` block's, after a
/// fallback mid-output, else the one that started it.
fn serving_model(turn: &Turn) -> Option<&str> {
    let fallback = turn.reply.iter().rev().find_map(|block| match &block.kind {
        BlockKind::Fallback { to, .. } if !to.is_empty() => Some(to.as_str()),
        _ => None,
    });
    fallback.or(turn.model.as_deref())
}

/// Whether a turn may be sent again.
fn retryable(turn: &Turn) -> bool {
    matches!(turn.state, TurnState::Failed(_) | TurnState::Refused)
}

/// What the user asked: the last text block of what was sent, after the
/// attached context.
fn question_of(turn: &Turn) -> String {
    (turn.user_content.last())
        .and_then(|block| block["text"].as_str())
        .unwrap_or_default()
        .to_owned()
}

/// The context items `turn` was sent with, read back from its user
/// content: [`render_user_content`] makes one tagged block per attachment,
/// in order, then the question, and the items read back render to the
/// same blocks. Empty when the content isn't laid out so.
fn items_of(turn: &Turn) -> Vec<ContextItem> {
    if turn.user_content.len() != turn.attachments.len() + 1 {
        return Vec::new();
    }
    let items: Option<Vec<ContextItem>> = (turn.attachments.iter())
        .zip(&turn.user_content)
        .map(|(attachment, block)| item_of(attachment, block["text"].as_str()?))
        .collect();
    items.unwrap_or_default()
}

fn item_of(attachment: &Attachment, tagged: &str) -> Option<ContextItem> {
    let path = || attachment.path.clone();
    let kind = match attachment.kind {
        AttachmentKind::File => ContextKind::File {
            path: path()?,
            rows: attachment.rows,
        },
        AttachmentKind::Selection => ContextKind::Selection {
            path: path()?,
            rows: attachment.rows?,
        },
        AttachmentKind::Diagnostics => ContextKind::Diagnostics,
        AttachmentKind::OpenEditors => ContextKind::OpenEditors,
    };
    let mut item = ContextItem {
        kind,
        label: attachment.label.clone(),
        text: String::new(),
    };
    // The item with no text renders as its opening tag, a newline and its
    // closing tag: what's between them in `tagged` is its text.
    let empty = render_user_content("", std::slice::from_ref(&item));
    let empty = empty.first()?["text"].as_str()?;
    let close = &empty[empty.rfind("</")?..];
    let open = empty.strip_suffix(close)?;
    item.text = tagged.strip_prefix(open)?.strip_suffix(close)?.to_owned();
    Some(item)
}

/// An attachment's metadata, for the transcript's chips.
fn attachment_of(item: &ContextItem) -> Attachment {
    let (kind, path, rows) = match &item.kind {
        ContextKind::File { path, rows } | ContextKind::ActiveFile { path, rows } => {
            (AttachmentKind::File, Some(path.clone()), *rows)
        }
        ContextKind::Selection { path, rows } => {
            (AttachmentKind::Selection, Some(path.clone()), Some(*rows))
        }
        ContextKind::Diagnostics => (AttachmentKind::Diagnostics, None, None),
        ContextKind::OpenEditors => (AttachmentKind::OpenEditors, None, None),
    };
    Attachment {
        kind,
        label: item.label.clone(),
        path,
        rows,
        estimate: item.estimate(),
    }
}

/// Whether `at` in `text` starts a word: at the start, or after
/// whitespace.
fn word_start(text: &fe_buffer::Text, at: usize) -> bool {
    let point = text.offset_to_point(at);
    let row = text.row_to_string(point.row);
    (row.get(..point.column as usize))
        .and_then(|before| before.chars().next_back())
        .is_none_or(char::is_whitespace)
}

/// Whether `mine`, an item the user attached, stands for the host's
/// `host`: the same item, the active file's file, the same rows selected,
/// or another copy of the diagnostics or the open editors, which a turn's
/// Edit brings back. (A turn's items come back with a newline their tags
/// added, so a selection is known by its path and rows.)
fn covers(mine: &ContextItem, host: &ContextItem) -> bool {
    match (&mine.kind, &host.kind) {
        (ContextKind::File { path, .. }, ContextKind::ActiveFile { path: active, .. }) => {
            path == active
        }
        (ContextKind::Selection { .. }, ContextKind::Selection { .. }) => mine.kind == host.kind,
        (ContextKind::Diagnostics, ContextKind::Diagnostics)
        | (ContextKind::OpenEditors, ContextKind::OpenEditors) => true,
        _ => mine == host,
    }
}

/// What a chip says: its label, the whole item's estimate, and whether
/// the budget cut it or left it out.
fn chip_text(chip: &Budgeted) -> String {
    let label = chip.item.label.as_str();
    let estimate = tokens(chip.estimate);
    match chip.fit {
        Fit::Whole => tr!("chat-view-chip", label = label, estimate = estimate),
        Fit::Truncated { .. } => {
            tr!(
                "chat-view-chip-truncated",
                label = label,
                estimate = estimate
            )
        }
        Fit::Dropped => tr!("chat-view-chip-dropped", label = label, estimate = estimate),
    }
    .to_string()
}

/// An estimate as a chip shows it: `~850`, `~1.2k`, `~32k`.
fn tokens(estimate: u32) -> String {
    if estimate < 1000 {
        return format!("~{estimate}");
    }
    let tenths = (estimate + 50) / 100;
    match tenths {
        ..100 if !tenths.is_multiple_of(10) => format!("~{}.{}k", tenths / 10, tenths % 10),
        ..100 => format!("~{}k", tenths / 10),
        _ => format!("~{}k", (estimate + 500) / 1000),
    }
}

/// A sent attachment's label, in the user's message.
fn chip(label: String, ui: &UiTheme) -> impl IntoElement {
    div()
        .px_2()
        .rounded_md()
        .border_1()
        .border_color(ui.border)
        .text_color(ui.muted_text)
        .child(label)
}
