//! The AI chat in the sidebar (the decision record:
//! `docs/decisions/5at38c8v89-ai-chat.md`, § 1): the Chat panel is made with
//! the dock and always on the rail, under Git Log, as it is; `chat.open`
//! ("Chat: Open") or its rail button shows it with the composer focused. The panel
//! holds `fe-chat-view`'s [`ChatView`] under a header with a New Chat
//! button (`chat.new`).
//!
//! - **Grants** (record § 9): the chat is a first-party plugin holding
//!   [`CHAT_CAPABILITIES`], granted without a prompt. Its provider is
//!   [`AnthropicProvider::with_client`] over them, so fe-net reaches
//!   `api.anthropic.com` only; `process.spawn:*` is the ceiling its tool
//!   loop's `run_command` runs under.
//! - **Tools** (the agents record's § 6, `chat_tool_loop.rs`): each chat's
//!   [`ToolLoop`] runs the calls its replies make, in trusted folders only.
//!   A chat not yet sent is offered the tools as the root's trust stands;
//!   once the root's trust is withdrawn, or the root changes, a chat's tools
//!   are withdrawn first of all, ending a turn under way. Continue, under
//!   the transcript, goes on with a turn that ended at the round or time
//!   limit.
//! - **The key** (record § 7): `ANTHROPIC_API_KEY` if set, and the header
//!   then says so; else the keychain's [`KEY_ACCOUNT`] entry under the app
//!   id, read on the background executor (the platform may ask the user),
//!   the view in its no-key state until it's read. It's read the first time
//!   the panel draws, not at launch, as the platform may ask the user;
//!   [`ChatPanel::reload_key`] reads it again. The view's Set API Key runs `chat.set_api_key`
//!   ("Chat: Set API Key…"), which shows a masked form in place of the chat
//!   (Enter or Save stores the trimmed text in the keychain, Escape or
//!   Cancel closes it); `chat.clear_api_key` deletes the entry. Its Open
//!   Settings runs `workbench.open_settings`.
//! - **New chats** take their model, effort, thinking, token limit and
//!   fallbacks from `[chat]` in the settings; a change to them leaves an
//!   open chat as it is.
//! - **The model picker** (`chat-model-picker`, "Opus 5.5 · Medium") in the
//!   header lists, in place of the chat as History does, the models and
//!   efforts [`picker_choices`] offers, the chat's own marked. A pick sets
//!   what the chat's next turn asks for (an empty chat's own model or
//!   effort); earlier turns go back as they were sent (record § 4). It
//!   doesn't write the settings.
//! - **The first-run notice** (record § 10) shows until Got It, which
//!   writes `<state_dir>/chats/notice-seen`.
//! - **Context** (record § 13; `chat_context.rs`): the selection, the
//!   active file, its diagnostics and the open editors, gathered again as
//!   the active editor or its selection changes while the panel shows, and
//!   when it gains focus; and the @files the user picks. The view budgets
//!   them to `chat.context_budget`.
//! - **Replies** (record § 8; `chat_apply.rs`): Apply on a code block
//!   proposes it in its file, or over the selection its turn was sent with,
//!   by dispatching `chat.propose_edit` as the AI actor; a link to a file
//!   under the root opens it.
//! - **Lane 1** (`crate::lanes`): every chat is the window's lane 1. A
//!   reply starting to stream is a send, which starts the lane's turn; the
//!   reply finishing, failing or being stopped ends it, as does a new chat
//!   taking the panel mid-reply.
//! - **Chats** (record § 11): each is kept at
//!   `<state_dir>/chats/<layout_key(root)>/<id>.json` (`no-folder` with no
//!   root) by [`ChatStore`], written after each finished turn on the
//!   background executor, and the folder's newest reopens with the panel.
//!   The header's History lists the folder's chats and opens one;
//!   `chat.delete` deletes the shown one. In an untrusted folder (record
//!   decision 6) chats stay in memory: nothing is read or written, and
//!   History lists the window's own.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::SystemTime,
};

use fe_acp::{
    AgentState,
    schema::{
        ContentBlock, SessionConfigId, SessionConfigKind, SessionConfigOption,
        SessionConfigOptionCategory, SessionConfigSelectOptions, SessionConfigValueId, SessionId,
        SessionModeId, SessionModeState, StopReason,
    },
};
use fe_chat::{
    AcpChat, ChatId, ChatKind, ChatProvider, ChatRecord, ChatSettings, ContextItem, ContextKind,
    Conversation, Effort, Rows, ScriptedProvider,
};
use fe_chat_anthropic::ApiKey;
use fe_chat_view::{ChatOptions, ChatView, ChatViewEvent, ToolEvent};
use fe_command::Invocation;
use fe_config::ChatEffort;
use fe_editor::{
    EditorModel,
    lane::{LaneEvent, LaneId},
};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EntityId, FocusHandle, Focusable,
    Global, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, PromptLevel,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window, div,
};
use kiln::{
    Cx,
    command::{Capability, Grants},
    core::secrets::{KeychainStore, SecretError, SecretStore},
    platform::command_actions::{dispatch_invocation, dispatch_window, typed_command},
    ui::{Button, TextField, TextFieldEvent, h_flex, ui_theme, v_flex},
};
use kiln_l10n::{Text, text, tr, verbatim};

use crate::{
    DockPanel, RootChanged, TrustChanged, Workbench,
    acp_host::{AcpHost, AcpHostEvent, CLAUDE_AGENT, Saved as AgentSaved, in_git_repository},
    acp_transcript::{AcpTranscript, Shown},
    chat_tool_loop::ToolLoop,
    dock::DockOp,
    workbench::toast::{self, Toast},
};

#[path = "chat_apply.rs"]
pub(crate) mod chat_apply;
pub(crate) use chat_apply::AGENT;
#[path = "chat_context.rs"]
pub(crate) mod chat_context;
#[path = "chat_store_worker.rs"]
pub(crate) mod chat_store_worker;

use chat_store_worker::{SaveState, Saved, Target, Worker, WorkerError};

use chat_context::MAX_FILE;

/// The AI chat in the sidebar: always on the rail, under Agents, a speech
/// bubble (the robot head is the Agents panel's, which lists the chat as
/// lane 1); focused when shown, as the composer takes the keys.
pub(crate) const SIDEBAR: crate::dock::SidebarPanel = crate::dock::SidebarPanel {
    panel: crate::DockPanel::new("chat"),
    name: verbatim!("Chat"),
    icon: fe_ui::Icon::MessageSquare,
    show_command: "chat.open",
    show_op: DockOp::ShowChat,
    order: 47,
    always_on_rail: true,
    focus_on_show: true,
};

/// What the built-in chat may do, in the plugin record's strings (record
/// § 9): read buffers for context, run commands for its tool loop (each
/// still decided by the agent permissions), and reach Anthropic's API. In
/// the order grants list them.
pub(crate) const CHAT_CAPABILITIES: [&str; 3] =
    ["buffer.read", "process.spawn:*", "net:api.anthropic.com"];

/// The environment variable a developer's key comes from (record § 7).
pub(crate) const KEY_VARIABLE: &str = "ANTHROPIC_API_KEY";

/// The variables the editor reads secrets from: a command the chat runs
/// doesn't inherit them. Any provider key added later joins this list.
pub(crate) const SECRET_VARIABLES: [&str; 1] = [KEY_VARIABLE];

/// The chat's key's account in the keychain, under the app id's service.
pub(crate) const KEY_ACCOUNT: &str = "chat.anthropic";

/// The command the view's Set API Key runs.
const SET_KEY_COMMAND: &str = "chat.set_api_key";

/// The command the view's Open Settings runs.
const SETTINGS_COMMAND: &str = "workbench.open_settings";

/// The file whose presence says the first-run notice was dismissed, in
/// the state directory.
const NOTICE_SEEN: &str = "chats/notice-seen";

/// The [`CHAT_CAPABILITIES`] as grants.
fn chat_grants() -> Grants {
    (CHAT_CAPABILITIES.iter())
        .map(|capability| Capability::parse(capability).expect("the chat's capabilities parse"))
        .collect()
}

/// The keychain service every key of the app's is under: the bare app id.
fn key_service() -> String {
    fe_config::paths::app_id().reverse_dns
}

/// Where the chat's key comes from: `env`, the environment's
/// [`KEY_VARIABLE`], first, else `store`'s [`KEY_ACCOUNT`] entry.
#[derive(Clone)]
pub(crate) struct KeySource {
    pub(crate) env: Option<String>,
    pub(crate) store: Arc<dyn SecretStore>,
}

impl Global for KeySource {}

impl KeySource {
    /// The app's, unless set otherwise: the process environment and the
    /// platform keychain. Under test, nothing unless set, so no test reads
    /// the developer's key.
    fn of(cx: &App) -> KeySource {
        if let Some(source) = cx.try_global::<KeySource>() {
            return source.clone();
        }
        if cfg!(test) {
            return KeySource {
                env: None,
                store: Arc::new(kiln::core::secrets::MemoryStore::new()),
            };
        }
        KeySource {
            env: std::env::var(KEY_VARIABLE).ok(),
            store: keychain(),
        }
    }
}

/// The platform keychain, opened on its first read: opening it connects
/// to the Secret Service on Linux, which is the background executor's to
/// do.
fn keychain() -> Arc<dyn SecretStore> {
    static KEYCHAIN: OnceLock<Arc<Keychain<KeychainStore>>> = OnceLock::new();
    KEYCHAIN
        .get_or_init(|| Arc::new(Keychain::new(KeychainStore::new)))
        .clone()
}

/// A store opened by `open` on its first use. One that fails to open is
/// opened again on the next use, as the Secret Service may be back.
struct Keychain<S> {
    store: OnceLock<S>,
    open: fn() -> Result<S, SecretError>,
}

impl<S> Keychain<S> {
    fn new(open: fn() -> Result<S, SecretError>) -> Self {
        Self {
            store: OnceLock::new(),
            open,
        }
    }

    fn store(&self) -> Result<&S, SecretError> {
        if let Some(store) = self.store.get() {
            return Ok(store);
        }
        let store = (self.open)()?;
        // Another thread may have opened it meanwhile: either will do.
        Ok(self.store.get_or_init(|| store))
    }
}

impl<S: SecretStore> SecretStore for Keychain<S> {
    fn get(
        &self,
        service: &str,
        account: &str,
    ) -> Result<Option<kiln::core::secrets::Secret>, SecretError> {
        self.store()?.get(service, account)
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
        self.store()?.set(service, account, secret)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
        self.store()?.delete(service, account)
    }
}

/// Where the key in use came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyOrigin {
    Environment,
    Keychain,
}

/// The state directory the notice's dismissal is kept in, when not
/// fe-config's.
pub(crate) struct ChatStateDir(pub(crate) Option<PathBuf>);

impl Global for ChatStateDir {}

/// `<state_dir>/chats/notice-seen`, unless the state directory is set
/// otherwise. Under test, none unless set, so no test touches the user's.
fn notice_file(cx: &App) -> Option<PathBuf> {
    Some(state_dir(cx)?.join(NOTICE_SEEN))
}

/// The state directory, unless set otherwise. Under test, none unless set.
fn state_dir(cx: &App) -> Option<PathBuf> {
    match cx.try_global::<ChatStateDir>() {
        Some(ChatStateDir(dir)) => dir.clone(),
        None if cfg!(test) => None,
        None => fe_config::paths::state_dir(),
    }
}

/// Where a folder's chats are kept: `<state_dir>/chats/<layout_key>` for
/// the canonical `root`, else `<state_dir>/chats/no-folder`.
#[cfg(test)]
pub(crate) fn chats_dir(state_dir: &Path, root: Option<&Path>) -> PathBuf {
    let canonical = root.map(canonical_root);
    folder_dir(state_dir, canonical.as_deref())
}

/// `root` with its symlinks resolved, or as it is if that fails.
fn canonical_root(root: &Path) -> PathBuf {
    dunce::canonicalize(root).unwrap_or_else(|_| root.to_owned())
}

/// The chats directory of the folder at `canonical`, which is worked out
/// from the root once.
fn folder_dir(state_dir: &Path, canonical: Option<&Path>) -> PathBuf {
    let folder = match canonical {
        Some(root) => kiln::core::layout::layout_key(root),
        None => "no-folder".to_owned(),
    };
    state_dir.join("chats").join(folder)
}

/// A folder as the chat sees it, fixed at one moment: its canonical root
/// and, with a state directory, where its chats are. A chat keeps the
/// folder it began in, whatever its root's name points to later.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Folder {
    root: Option<PathBuf>,
    target: Option<Target>,
}

/// A model picker row's choice.
enum Pick {
    Model(String),
    Effort(Effort),
}

/// A chat in History.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HistoryRow {
    pub(crate) id: ChatId,
    pub(crate) title: String,
    pub(crate) updated: SystemTime,
}

impl HistoryRow {
    fn label(&self) -> Text {
        let title = if self.title.is_empty() {
            tr!("workbench-chat-untitled").to_string()
        } else {
            self.title.clone()
        };
        let ago = SystemTime::now()
            .duration_since(self.updated)
            .unwrap_or_default()
            .as_secs();
        let when = match ago {
            0..60 => tr!("workbench-chat-ago-now").to_string(),
            60..3600 => tr!("workbench-chat-ago-minutes", count = ago / 60).to_string(),
            3600..86400 => tr!("workbench-chat-ago-hours", count = ago / 3600).to_string(),
            _ => tr!("workbench-chat-ago-days", count = ago / 86400).to_string(),
        };
        text!("workbench-chat-history-label", title = title, when = when)
    }
}

/// What the model picker offers: models and efforts, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PickerChoices {
    pub(crate) models: Vec<String>,
    pub(crate) efforts: Vec<Effort>,
}

/// The efforts, least first.
const EFFORTS: [Effort; 5] = [
    Effort::Low,
    Effort::Medium,
    Effort::High,
    Effort::XHigh,
    Effort::Max,
];

/// What the picker offers for `conversation`: the models the app knows,
/// then the chat's own if it isn't one of them (typed into the settings),
/// and the five efforts. The one place the lists come from, so another
/// kind of chat can offer its own.
pub(crate) fn picker_choices(conversation: &Conversation) -> PickerChoices {
    let mut models: Vec<String> = (fe_config::chat_models::KNOWN.iter())
        .map(|model| (*model).to_owned())
        .collect();
    if !models.contains(&conversation.model) {
        models.push(conversation.model.clone());
    }
    PickerChoices {
        models,
        efforts: EFFORTS.to_vec(),
    }
}

/// An effort's name, such as "Medium".
fn effort_label(effort: Effort) -> Text {
    match effort {
        Effort::Low => text!("workbench-chat-effort-low"),
        Effort::Medium => text!("workbench-chat-effort-medium"),
        Effort::High => text!("workbench-chat-effort-high"),
        Effort::XHigh => text!("workbench-chat-effort-xhigh"),
        Effort::Max => text!("workbench-chat-effort-max"),
    }
}

/// The picker button's label for `conversation`: its model and effort, as
/// "Opus 5.5 · Medium".
pub(crate) fn picker_label(conversation: &Conversation) -> Text {
    let model = fe_config::chat_models::label(&conversation.model).to_owned();
    let effort = effort_label(conversation.effort).resolve().to_string();
    text!(
        "workbench-chat-model-effort",
        model = model,
        effort = effort
    )
}

/// Writes the empty `file`, its directory made private if it's new.
fn write_notice_seen(file: &Path) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir)?;
    }
    std::fs::write(file, "")
}

/// A new chat's settings and options, from `[chat]` in the settings.
fn new_chat_settings(cx: &App) -> (ChatSettings, ChatOptions) {
    let chat = kiln::platform::config::settings::<fe_config::Settings>(cx)
        .chat
        .clone();
    let effort = match chat.effort {
        ChatEffort::Low => Effort::Low,
        ChatEffort::Medium => Effort::Medium,
        ChatEffort::High => Effort::High,
        ChatEffort::Xhigh => Effort::XHigh,
        ChatEffort::Max => Effort::Max,
    };
    let settings = ChatSettings {
        model: chat.model,
        effort,
        show_thinking: chat.show_thinking,
        max_tokens: chat.max_tokens,
        effort_message_models: fe_config::chat_models::EFFORT_MESSAGE_MODELS,
    };
    let options = ChatOptions {
        max_tokens: chat.max_tokens,
        fallbacks: chat.fallbacks,
    };
    (settings, options)
}

/// Makes the provider for a key in tests, in place of Anthropic's.
#[cfg(test)]
pub(crate) type ProviderFactory =
    std::rc::Rc<dyn Fn(&ApiKey, ChatOptions) -> Arc<dyn ChatProvider>>;

#[cfg(test)]
struct TestProviders(ProviderFactory);

#[cfg(test)]
impl Global for TestProviders {}

/// The AI chat in the sidebar: see the module docs.
pub(crate) struct ChatPanel {
    /// The workbench whose context it attaches: its window's, from its
    /// first draw.
    workbench: Option<WeakEntity<Workbench>>,
    view: Entity<ChatView>,
    /// The current chat's tool loop, made and dropped with its view.
    tool_loop: Entity<ToolLoop>,
    /// The current chat's options.
    options: ChatOptions,
    grants: Grants,
    /// The key in use and where it came from.
    key: Option<(KeyOrigin, ApiKey)>,
    /// The provider the key makes, which the view and inline edits use.
    current: Option<Arc<dyn ChatProvider>>,
    /// The keychain read under way: dropping it drops its answer.
    reading: Option<Task<()>>,
    /// Whether the first-run notice shows, in a chat started now.
    notice: bool,
    /// The active editor followed, to gather again as it changes.
    watched: Option<(EntityId, Subscription)>,
    /// Whether a gathering is to run once the current update's out.
    gathering: bool,
    /// The active file as it was when its real path last passed
    /// [`chat_context::vet_text`]: what the automatic context may come from.
    vetted: Option<ActiveFile>,
    /// The vetting under way: dropping it drops its answer.
    vetting: Option<Task<()>>,
    /// Counts the root's changes and its trust's: a vetting made under an
    /// earlier count doesn't stand.
    generation: u64,
    /// Whether the key has been read, or a read asked for.
    key_read: bool,
    /// How many key forms have been shown.
    forms_made: u64,
    /// Keychain writes not yet run, oldest first: they run one at a time,
    /// in the order asked, whatever happens to the form.
    writes: std::collections::VecDeque<Write>,
    /// The write under way, which the panel owns, so a form closed
    /// meanwhile doesn't drop it.
    writing: Option<Task<()>>,
    /// The key form, while it shows in place of the chat.
    key_form: Option<KeyForm>,
    /// Applying the replies' code blocks.
    applies: chat_apply::Applies,
    /// The window, for the replies that need it.
    window: AnyWindowHandle,
    /// Whether the folder's newest chat was opened, or given up on.
    restored: bool,
    /// The restoring under way: dropping it drops its answer.
    restoring: Option<Task<()>>,
    /// Counts the views made: an answer for an earlier one doesn't stand.
    views_made: u64,
    /// Chats finished while the folder is untrusted, or has no state
    /// directory, oldest first.
    memory: Vec<(Folder, Conversation, SystemTime)>,
    /// The root the shown chat belongs to.
    home: Folder,
    /// The shown chat's lease on its folder, which it gives up on leaving.
    lease: Option<u64>,
    /// Whether the shown chat was written out on leaving its folder.
    departed: bool,
    /// The chats whose failed save was shown.
    save_failed: HashSet<ChatId>,
    /// Each chat as the store last held it for this window: what it
    /// loaded, or acknowledged writing. A chat that differs has turns the
    /// store hasn't acknowledged (pending, or rejected), and is the only
    /// kind written.
    acked: HashMap<ChatId, Conversation>,
    /// Each chat's revision in the store: the one its snapshot derives
    /// from, which a save must still find there. Shared with the saves
    /// queued, which run in order and move it on.
    bases: HashMap<ChatId, Arc<SaveState>>,
    /// History, while it shows in place of the chat.
    history: Option<Vec<HistoryRow>>,
    /// Whether the model picker shows in place of the chat.
    picker: bool,
    /// The listing under way: dropping it drops its answer.
    listing: Option<Task<()>>,
    /// The chat (by `views_made`) and prompt an ask is to send once the keychain's key is read.
    pending_send: Option<(u64, String)>,
    /// Whether lane 1's turn was started by a reply streaming, and not yet
    /// ended.
    in_turn: bool,
    /// The shown chat's Claude Agent side, when it is a Claude Agent chat.
    agent: Option<AgentChat>,
    /// The agent a new chat starts with: the one last used in the window.
    choice: ChatKind,
    /// Each Claude Agent chat as the store last held it, as `acked` holds
    /// API chats.
    acked_agent: HashMap<ChatId, AcpChat>,
    /// Whether the Claude Agent notice shows over a Claude Agent chat.
    agent_notice: bool,
    /// How many Claude Agent chats were shown: an answer for an earlier
    /// one doesn't land.
    agents_made: u64,
    /// The view's events, its gaining focus, its changes, and its answers
    /// to permission prompts.
    _view: [Subscription; 4],
    /// The workbench's changes, and its root's and its trust's.
    _workbench: Vec<Subscription>,
}

/// A change to the keychain's key.
enum Write {
    /// The key, from the form with this id.
    Save(u64, String),
    Clear,
}

/// The form that takes a key.
struct KeyForm {
    field: Entity<TextField>,
    /// Which form this is, for the saves made from it.
    id: u64,
    /// Whether its key is queued or being stored: a second save waits.
    saving: bool,
    _field_events: Subscription,
}

#[kiln::command(context = "chat")]
impl ChatPanel {
    /// Chat: Open
    ///
    /// Shows the AI chat in the sidebar, focused, making it the first time.
    // The workbench's to do: from inside the panel, it goes on to `init`'s
    // listener as it does from anywhere else.
    // Not offered in a remote window (D § 10): hidden from its palette.
    #[command(id = "chat.open", context = "workbench && !remote")]
    fn open_chat(&mut self, cx: &mut Cx<Self>) {
        cx.propagate();
    }

    /// Chat: Set API Key…
    ///
    /// Asks for the chat's Anthropic API key, to keep in the system keychain.
    // As `chat.open`, the workbench's to do.
    #[command(id = "chat.set_api_key", context = "workbench")]
    fn set_api_key(&mut self, cx: &mut Cx<Self>) {
        cx.propagate();
    }

    /// Chat: Clear API Key
    ///
    /// Deletes the chat's Anthropic API key from the system keychain.
    #[command(id = "chat.clear_api_key", context = "workbench")]
    fn clear_api_key(&mut self, cx: &mut Cx<Self>) {
        cx.propagate();
    }

    /// Chat: Ask About Selection
    ///
    /// Opens the chat with the active editor's selection attached, or its
    /// current row if nothing is selected, and focuses the composer. Works in
    /// an untrusted folder: the selection is the user's own.
    // As `chat.open`, the workbench's to do.
    #[command(id = "chat.ask_about_selection", context = "editor && !remote")]
    fn ask_about_selection(&mut self, cx: &mut Cx<Self>) {
        cx.propagate();
    }

    /// Delete Chat
    ///
    /// Asks, then deletes the shown chat's file, or drops it if it is kept
    /// in memory only, and starts a new chat.
    #[command(id = "chat.delete")]
    fn delete_chat(&mut self, cx: &mut Cx<Self>) {
        self.confirm_delete(cx.window, cx.cx);
    }

    /// New Chat
    ///
    /// Starts a chat with the chat settings as they are now.
    #[command(id = "chat.new", context = "chat && !remote")]
    fn new_chat(&mut self, cx: &mut Cx<Self>) {
        self.start_chat(cx.window, cx.cx);
        let focus = self.focus_handle(cx.cx);
        cx.window.focus(&focus, cx.cx);
    }
}

impl ChatPanel {
    /// A panel with a new chat; the key is read, and the context of its
    /// window's workbench followed, when it first draws.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let notice = notice_file(cx).is_none_or(|file| !file.exists());
        let grants = chat_grants();
        let (view, tool_loop, options, view_subscriptions) =
            Self::chat_view(notice, None, false, &grants, window, cx);
        let agent_notice = agent_notice_file(cx).is_none_or(|file| !file.exists());
        Self {
            workbench: None,
            view,
            tool_loop,
            options,
            grants,
            key: None,
            current: None,
            reading: None,
            notice,
            watched: None,
            gathering: false,
            vetted: None,
            vetting: None,
            generation: 0,
            key_read: false,
            forms_made: 0,
            writes: Default::default(),
            writing: None,
            key_form: None,
            applies: chat_apply::Applies::new(),
            window: window.window_handle(),
            restored: false,
            restoring: None,
            views_made: 0,
            memory: Vec::new(),
            home: Folder::default(),
            lease: None,
            departed: false,
            save_failed: HashSet::new(),
            acked: HashMap::new(),
            bases: HashMap::new(),
            history: None,
            picker: false,
            listing: None,
            pending_send: None,
            in_turn: false,
            agent: None,
            choice: ChatKind::Api,
            acked_agent: HashMap::new(),
            agent_notice,
            agents_made: 0,
            _view: view_subscriptions,
            _workbench: Vec::new(),
        }
    }

    /// A view of a new chat, from the settings now, with no provider until
    /// the key is applied, its tool loop under `grants`, and the
    /// subscriptions to its events, its gaining focus, its changes and its
    /// permission answers. A `hosted` view is a Claude Agent chat's: no
    /// provider, the API notice not shown, and its tool loop idle.
    fn chat_view(
        notice: bool,
        conversation: Option<Conversation>,
        hosted: bool,
        grants: &Grants,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (
        Entity<ChatView>,
        Entity<ToolLoop>,
        ChatOptions,
        [Subscription; 4],
    ) {
        let (settings, options) = new_chat_settings(cx);
        let notice = notice && conversation.is_none() && !hosted;
        let budget = kiln::platform::config::settings::<fe_config::Settings>(cx)
            .chat
            .context_budget;
        let view = cx.new(|cx| {
            // `ChatView::new` takes a provider; this one never runs, as
            // the key's provider, or none, replaces it at once.
            let placeholder = Arc::new(ScriptedProvider::new([]));
            let conversation = conversation.unwrap_or_else(|| Conversation::new(&settings));
            let mut view = if hosted {
                ChatView::hosted(conversation, options, window, cx)
            } else {
                ChatView::new(placeholder, conversation, options, window, cx)
            };
            view.set_provider(None, cx);
            view.set_effort_message_models(settings.effort_message_models);
            view.set_notice(notice, cx);
            view.set_context_budget(budget, cx);
            view
        });
        let events = cx.subscribe_in(&view, window, Self::view_event);
        let focus = view.focus_handle(cx);
        let focused = cx.on_focus_in(&focus, window, |this, _, cx| {
            // What was a file may be a link now.
            this.vetted = None;
            this.gather(cx);
        });
        // A turn sent keeps the selection it was sent with.
        let changed = cx.observe(&view, |this, _, cx| {
            this.note_turns(cx);
            this.note_send(cx);
        });
        // A Claude Agent chat's answers go to its agent.
        let answers = cx.subscribe(&view, |panel, _, event: &ToolEvent, cx| {
            if let (ToolEvent::PermissionAnswered { tool, answer, .. }, Some(agent)) =
                (event, &panel.agent)
            {
                let (chat, host) = (agent.id, agent.host.clone());
                host.update(cx, |host, cx| host.answer(chat, tool, answer.clone(), cx));
            }
        });
        let tool_loop = cx.new(|cx| ToolLoop::new(&view, grants.clone(), window, cx));
        (
            view,
            tool_loop,
            options,
            [events, focused, changed, answers],
        )
    }

    /// The shown folder now: its root canonical, its chats' directory
    /// worked out from that.
    fn current_folder(&self, cx: &App) -> Folder {
        let root = self.current_root(cx).map(|root| canonical_root(&root));
        let target = state_dir(cx).map(|state| Target {
            dir: folder_dir(&state, root.as_deref()),
            root: root.clone(),
        });
        Folder { root, target }
    }

    /// Has the worker track the shown folder, trusted as the decisions say
    /// now, which are the app's and not this window's: a folder no window
    /// shows is followed too.
    fn track_current(&self, cx: &mut Context<Self>) -> Folder {
        let folder = self.current_folder(cx);
        if let Some(target) = &folder.target {
            let trusted = folder_trusted(target.root.as_deref(), cx);
            Worker::of(cx).track(target, trusted);
        }
        folder
    }

    /// Makes `folder` the shown chat's. Within one folder the lease, and
    /// what was asked under it, stands; a new folder has a lease of its own.
    fn adopt(&mut self, folder: Folder, cx: &mut Context<Self>) {
        let worker = Worker::of(cx);
        let same = folder == self.home && self.lease.is_some() && !self.departed;
        if !same {
            if let Some(lease) = self.lease.take() {
                worker.release(lease);
            }
            self.lease = folder.target.as_ref().map(|_| worker.lease());
            self.home = folder;
            self.departed = false;
        }
    }

    /// Permission for the chats of the folder the shown chat is from, held
    /// by its lease.
    fn home_token(&self, cx: &mut Context<Self>) -> Option<chat_store_worker::Token> {
        let target = self.home.target.clone()?;
        Worker::of(cx).token_leased(&target, self.lease?)
    }

    /// Permission for the shown folder, as the shown chat's lease holds it:
    /// none while the chat is another folder's.
    fn current_token(&self, cx: &mut Context<Self>) -> Option<chat_store_worker::Token> {
        self.workbench()?;
        if self.track_current(cx) != self.home {
            return None;
        }
        self.home_token(cx)
    }

    /// Opens the folder's newest chat, once, if the shown one is untouched:
    /// waits for the workbench, and for its root's trust to be known.
    fn restore(&mut self, cx: &mut Context<Self>) {
        if self.restored {
            return;
        }
        let Some(token) = self.current_token(cx) else {
            // Memory-only, or not known yet: nothing to read.
            return;
        };
        self.restored = true;
        let (views, generation) = (self.views_made, self.generation);
        let read = Worker::of(cx).newest(token);
        let handle = self.window;
        self.restoring = Some(cx.spawn(async move |panel, cx| {
            // A Claude Agent chat waits for History: reopening it starts
            // Claude Code.
            let Ok(Some((ChatRecord::Api(conversation), revision))) = read.await else {
                return;
            };
            cx.update_window(handle, |_, window, cx| {
                panel
                    .update(cx, |panel, cx| {
                        panel.restoring = None;
                        let view = panel.view.read(cx);
                        let untouched = view.conversation().turns.is_empty()
                            && view.composer_text(cx).is_empty();
                        if panel.views_made == views && panel.generation == generation && untouched
                        {
                            panel.adopt_disk(&conversation, revision);
                            panel.show_chat(Some(conversation), window, cx);
                        }
                    })
                    .ok();
            })
            .ok();
        }));
    }

    /// Keeps the shown chat, if it has finished turns, under the folder it
    /// began in: written if that folder is trusted, else in the window's
    /// memory.
    fn remember_chat(&mut self, cx: &mut Context<Self>) {
        if self.agent.is_some() {
            return self.remember_agent(cx);
        }
        let conversation = self.view.read(cx).conversation();
        if conversation.turns.is_empty() || self.departed {
            return;
        }
        let conversation = conversation.clone();
        // The window keeps its own snapshot whatever becomes of the write.
        self.keep_in_memory(conversation.clone());
        if let Some(token) = self.home_token(cx) {
            let origin = self.home.clone();
            self.save_chat(token, origin, conversation, cx);
        }
    }

    /// Whether `conversation` has turns the store hasn't acknowledged. A
    /// chat only looked at isn't written: another window may have gone on
    /// with it.
    fn dirty(&self, conversation: &Conversation) -> bool {
        self.acked.get(&conversation.id) != Some(conversation)
    }

    /// The store now holds `conversation` at `revision`, as it was loaded.
    fn adopt_disk(&mut self, conversation: &Conversation, revision: u64) {
        // A state of its own: saves queued under the old one keep to it.
        self.bases.insert(conversation.id, SaveState::new(revision));
        self.acked.insert(conversation.id, conversation.clone());
    }

    /// Saves `conversation` of folder `origin` under `token` if it has
    /// unacknowledged turns. The write is compare-and-swap on the revision
    /// the chat derives from; one that finds the file written meanwhile
    /// writes nothing, and the chat goes on as a copy.
    fn save_chat(
        &mut self,
        token: chat_store_worker::Token,
        origin: Folder,
        conversation: Conversation,
        cx: &mut Context<Self>,
    ) {
        let worker = Worker::of(cx);
        if !self.dirty(&conversation) {
            worker.release_token(token);
            return;
        }
        let base = (self.bases.entry(conversation.id))
            .or_insert_with(|| SaveState::new(0))
            .clone();
        let saved = worker.save(token, ChatRecord::Api(conversation.clone()), base);
        cx.spawn(async move |panel, cx| {
            let result = saved.await;
            panel
                .update(cx, |panel, cx| {
                    panel.saved(conversation, origin, result, cx)
                })
                .ok();
        })
        .detach();
    }

    /// What became of a save: acknowledged, refused for trust or quitting
    /// (the chat stays unacknowledged), failed (shown once per chat), or
    /// diverged.
    fn saved(
        &mut self,
        conversation: Conversation,
        origin: Folder,
        result: Result<Saved, WorkerError>,
        cx: &mut Context<Self>,
    ) {
        let id = conversation.id;
        match result {
            Ok(Saved::Written {
                id: at,
                title,
                revision,
            }) => {
                self.acked.insert(id, conversation.clone());
                if at != id {
                    // Written in the copy the chat went on in.
                    self.note_copy(conversation, origin, at, title, revision);
                }
            }
            Ok(Saved::Copied {
                id: at,
                title,
                revision,
            }) => {
                // The file stands, the turns are safe in the copy (written by
                // the save itself), and the chat in view is left as it is.
                self.acked.insert(id, conversation.clone());
                self.note_copy(conversation, origin, at, title, revision);
                toast::show(
                    cx,
                    Toast::warning(tr!("workbench-chat-changed-elsewhere").to_string()),
                );
            }
            Err(error) => self.save_failed(id, error, cx),
        }
    }

    /// Chat `id`'s save failed: shown once per chat.
    fn save_failed(&mut self, id: ChatId, error: WorkerError, cx: &mut Context<Self>) {
        match error {
            WorkerError::Store(error) => {
                log::warn!("chat: couldn't save chat {id}: {error}");
                // Once a chat, not on every turn.
                if self.save_failed.insert(id) {
                    toast::show(
                        cx,
                        Toast::error(
                            tr!("workbench-chat-cant-save", error = error.to_string()).to_string(),
                        ),
                    );
                }
            }
            WorkerError::Diverged => {
                log::warn!("chat: the copy of chat {id} was changed elsewhere");
            }
            _ => {}
        }
    }

    /// The window's own record of copy `at`, which holds `conversation` and
    /// is on disk at `revision`: as good as loaded, so it opens from the
    /// file, and its retained snapshot is the latest.
    fn note_copy(
        &mut self,
        conversation: Conversation,
        origin: Folder,
        at: ChatId,
        title: String,
        revision: u64,
    ) {
        let mut copy = conversation;
        (copy.id, copy.title) = (at, title);
        self.bases.insert(at, SaveState::new(revision));
        self.acked.insert(at, copy.clone());
        self.memory.retain(|(_, chat, _)| chat.id != at);
        self.memory.push((origin, copy, SystemTime::now()));
    }

    /// Keeps `conversation` in the window's memory under its folder, newest
    /// last.
    fn keep_in_memory(&mut self, conversation: Conversation) {
        self.memory
            .retain(|(_, chat, _)| chat.id != conversation.id);
        let home = self.home.clone();
        self.memory.push((home, conversation, SystemTime::now()));
    }

    /// The chat in view is leaving its folder: what it holds is written once
    /// under a token of its own (or kept in memory), and what was asked
    /// under its lease before is refused.
    fn depart(&mut self, cx: &mut Context<Self>) {
        let conversation = self.view.read(cx).conversation().clone();
        if conversation.turns.is_empty() || self.departed {
            return;
        }
        let worker = Worker::of(cx);
        if self.agent.is_some() {
            if let Some(lease) = self.lease.take() {
                worker.release(lease);
            }
            self.departed = true;
            let once = (self.home.target.as_ref()).and_then(|target| worker.token_once(target));
            if let Some(token) = once {
                self.save_agent(token, cx);
            }
            return;
        }
        if let Some(lease) = self.lease.take() {
            worker.release(lease);
        }
        self.departed = true;
        self.keep_in_memory(conversation.clone());
        let origin = self.home.clone();
        let once = origin
            .target
            .as_ref()
            .and_then(|target| worker.token_once(target));
        if let Some(token) = once {
            self.save_chat(token, origin, conversation, cx);
        }
    }

    /// The root now, which the shown chat belongs to unless it changed.
    fn current_root(&self, cx: &App) -> Option<PathBuf> {
        let workbench = self.workbench()?;
        workbench.read(cx).root().map(Path::to_owned)
    }

    /// Shows or closes History: the folder's chats newest first, from disk
    /// where it is trusted, with the window's own not written, so that
    /// those chats are listed whatever the trust has been since.
    fn toggle_history(&mut self, cx: &mut Context<Self>) {
        self.picker = false;
        if self.history.take().is_some() || self.listing.take().is_some() {
            cx.notify();
            return;
        }
        let Some(token) = self.current_token(cx) else {
            self.history = Some(self.memory_rows(&[], cx));
            cx.notify();
            return;
        };
        let generation = self.generation;
        let list = Worker::of(cx).list(token);
        self.listing = Some(cx.spawn(async move |panel, cx| {
            let rows: Vec<HistoryRow> = match list.await {
                Ok(summaries) => (summaries.into_iter())
                    .map(|summary| HistoryRow {
                        id: summary.id,
                        title: summary.title,
                        updated: summary.updated,
                    })
                    .collect(),
                Err(WorkerError::Store(error)) => {
                    log::warn!("chat: couldn't list the chats: {error}");
                    Vec::new()
                }
                Err(_) => return,
            };
            panel
                .update(cx, |panel, cx| {
                    panel.listing = None;
                    // The root or its trust changed meanwhile.
                    if panel.generation == generation {
                        let ids: Vec<ChatId> = rows.iter().map(|row| row.id).collect();
                        let mut rows = rows;
                        rows.extend(panel.memory_rows(&ids, cx));
                        rows.sort_by_key(|row| std::cmp::Reverse(row.updated));
                        panel.history = Some(rows);
                        cx.notify();
                    }
                })
                .ok();
        }));
    }

    /// The window's own chats of the shown folder, newest first, but for
    /// those in `except`.
    fn memory_rows(&self, except: &[ChatId], cx: &App) -> Vec<HistoryRow> {
        let folder = self.current_folder(cx);
        (self.memory.iter().rev())
            .filter(|(at, chat, _)| *at == folder && !except.contains(&chat.id))
            .map(|(_, chat, updated)| HistoryRow {
                id: chat.id,
                title: chat.title.clone(),
                updated: *updated,
            })
            .collect()
    }

    /// Opens chat `id` from History: a streaming reply is stopped and kept
    /// first.
    fn open_history_chat(&mut self, id: ChatId, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_and_remember(window, cx);
        let shown = self.view.read(cx).conversation().clone();
        // This window's own copy: the shown chat, or what it retained. It is
        // all untrusted History has.
        let folder = self.current_folder(cx);
        let local = if shown.id == id && !shown.turns.is_empty() {
            Some(shown.clone())
        } else {
            (self.memory.iter())
                .find(|(at, chat, _)| *at == folder && chat.id == id)
                .map(|(_, chat, _)| chat.clone())
        };
        let Some(token) = self.current_token(cx) else {
            self.open_chosen(local, id, window, cx);
            return;
        };
        let load = Worker::of(cx).load(token, id);
        let (handle, views, generation) = (self.window, self.views_made, self.generation);
        self.listing = Some(cx.spawn(async move |panel, cx| {
            let result = load.await;
            cx.update_window(handle, |_, window, cx| {
                panel
                    .update(cx, |panel, cx| {
                        panel.listing = None;
                        if panel.views_made != views || panel.generation != generation {
                            return;
                        }
                        // The user went on in the chat meanwhile: it stays as
                        // it is, with its draft.
                        if *panel.view.read(cx).conversation() != shown {
                            return;
                        }
                        match result {
                            Ok((ChatRecord::Api(disk), revision)) => {
                                panel.open_loaded(local, disk, revision, folder, window, cx)
                            }
                            Ok((ChatRecord::Acp(_), _)) if shown.id == id => {
                                panel.history = None;
                                cx.notify();
                            }
                            Ok((ChatRecord::Acp(chat), revision)) => {
                                panel.show_agent_chat(Some((chat, revision)), window, cx)
                            }
                            Err(WorkerError::Store(error)) if local.is_none() => {
                                toast::show(
                                    cx,
                                    Toast::error(
                                        tr!("workbench-chat-cant-open", error = error.to_string())
                                            .to_string(),
                                    ),
                                );
                            }
                            Err(_) => panel.open_chosen(local, id, window, cx),
                        }
                    })
                    .ok();
            })
            .ok();
        }));
    }

    /// Opens a chat whose file is `disk` at `revision`, given this window's
    /// own copy `local`:
    /// - with no turns the store hasn't acknowledged, the file is the chat,
    ///   even at the same length;
    /// - with some, derived from this revision, the copy is the chat and is
    ///   written;
    /// - with some, derived from another, the file stands and the copy goes
    ///   on as a chat of its own.
    fn open_loaded(
        &mut self,
        local: Option<Conversation>,
        disk: Conversation,
        revision: u64,
        origin: Folder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = disk.id;
        let Some(local) = local else {
            self.adopt_disk(&disk, revision);
            self.show_chat(Some(disk), window, cx);
            return;
        };
        if !self.dirty(&local) {
            self.adopt_disk(&disk, revision);
            if local == disk {
                self.open_chosen(Some(local), id, window, cx);
            } else {
                self.show_chat(Some(disk), window, cx);
            }
            return;
        }
        let state = self.bases.get(&id).cloned();
        let derived = state.as_ref().map_or(0, |state| state.revision());
        let gone_to_copy = state.as_ref().is_some_and(|state| state.has_copy());
        if derived == revision && !gone_to_copy {
            self.open_chosen(Some(local.clone()), id, window, cx);
            if let Some(token) = self.home_token(cx) {
                self.save_chat(token, origin, local, cx);
            }
        } else {
            // Derived from another revision: the file stands. The turns
            // not acknowledged are written, by the worker, as a copy.
            if !gone_to_copy && let Some(token) = self.home_token(cx) {
                self.save_chat(token, origin, local, cx);
            }
            self.adopt_disk(&disk, revision);
            self.show_chat(Some(disk), window, cx);
        }
    }

    /// Shows `chosen` for chat `id`; if that is the chat already shown it
    /// stays as it is, and History closes.
    fn open_chosen(
        &mut self,
        chosen: Option<Conversation>,
        id: ChatId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.view.read(cx).conversation();
        if shown.id == id
            && chosen
                .as_ref()
                .is_some_and(|c| c.turns.len() <= shown.turns.len())
        {
            self.history = None;
            cx.notify();
            return;
        }
        self.show_chat(chosen, window, cx);
    }

    /// Stops the turn as the chat's Stop button does: every permission
    /// prompt waiting is refused and the reply stops, so lane 1's turn
    /// ends.
    pub(crate) fn stop_turn(&mut self, cx: &mut Context<Self>) {
        self.view.update(cx, ChatView::stop_turn);
    }

    /// Stops a streaming reply, then keeps the chat as it is.
    fn stop_and_remember(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view.read(cx).is_streaming() {
            self.view.update(cx, |view, cx| {
                kiln::with_cx(window, cx, |cx| view.stop_reply(cx));
            });
        }
        self.remember_chat(cx);
    }

    /// Asks whether to delete the shown chat, and does.
    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conversation = self.view.read(cx).conversation();
        if conversation.turns.is_empty() {
            return;
        }
        let (id, title) = (conversation.id, conversation.title.clone());
        // Deleted where it began, whatever has happened to the window since.
        let origin = self.home.clone();
        let answer = window.prompt(
            PromptLevel::Warning,
            &tr!("workbench-chat-delete-title"),
            Some(&tr!("workbench-chat-delete-detail", title = title.as_str())),
            &[
                tr!("workbench-chat-delete").to_string().as_str(),
                tr!("workbench-chat-cancel").to_string().as_str(),
            ],
            cx,
        );
        let handle = self.window;
        cx.spawn(async move |panel, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            cx.update_window(handle, |_, window, cx| {
                panel
                    .update(cx, |panel, cx| {
                        panel.delete_chat_now(id, origin, window, cx)
                    })
                    .ok();
            })
            .ok();
        })
        .detach();
    }

    /// Deletes chat `id`'s file under `origin`, the folder it began in, or
    /// its in-memory copy, and starts a new chat if it's the shown one. The
    /// worker checks the folder's trust when it runs.
    fn delete_chat_now(
        &mut self,
        id: ChatId,
        origin: Folder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.memory.retain(|(_, chat, _)| chat.id != id);
        if let Some(target) = &origin.target {
            let worker = Worker::of(cx);
            // Under the lease while the chat is still in its folder; else
            // as the user's confirmation, once. Files already written stay
            // when the root turned untrusted, until the user deletes them in
            // a trusted folder.
            let held = (origin == self.home && !self.departed)
                .then_some(self.lease)
                .flatten();
            let token = match held {
                Some(lease) => worker.token_leased(target, lease),
                None => worker.token_once(target),
            };
            if let Some(token) = token {
                let deleted = worker.delete(token, id);
                cx.spawn(async move |panel, cx| {
                    let failure = match deleted.await {
                        Ok(()) => {
                            panel
                                .update(cx, |panel, _| {
                                    panel.acked.remove(&id);
                                    panel.bases.remove(&id);
                                })
                                .ok();
                            return;
                        }
                        Err(WorkerError::Store(error)) => {
                            log::warn!("chat: couldn't delete chat {id}: {error}");
                            error.to_string()
                        }
                        Err(WorkerError::Stale) => tr!("workbench-chat-untrusted").to_string(),
                        Err(_) => return,
                    };
                    panel
                        .update(cx, |_, cx| {
                            toast::show(
                                cx,
                                Toast::error(
                                    tr!("workbench-chat-cant-delete", failure = failure.as_str())
                                        .to_string(),
                                ),
                            );
                        })
                        .ok();
                })
                .detach();
            }
        }
        // Deleted, not saved again on leaving.
        self.acked_agent.remove(&id);
        if self.agent.as_ref().is_some_and(|agent| agent.id == id) {
            self.discard_agent(cx);
        }
        if self.view.read(cx).conversation().id == id {
            self.start_chat(window, cx);
        }
    }

    /// Shows the key form in place of the chat, focused and empty.
    fn show_key_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_form.is_none() {
            self.forms_made += 1;
            let field = cx.new(|cx| {
                TextField::new(window, cx)
                    .placeholder(text!("workbench-chat-key-placeholder"))
                    .masked(true)
            });
            let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| {
                if *event == TextFieldEvent::Submitted {
                    this.save_key(window, cx);
                }
            });
            self.key_form = Some(KeyForm {
                field,
                id: self.forms_made,
                saving: false,
                _field_events: events,
            });
        }
        if let Some(form) = &self.key_form {
            let focus = form.field.focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// Closes the key form, forgetting what was typed, and focuses the
    /// composer.
    pub(crate) fn close_key_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_form.take().is_some() {
            let focus = self.view.focus_handle(cx);
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    /// Queues storing the form's text, trimmed, in the keychain; when it's
    /// stored the form closes and the key is read again, and an error is a
    /// toast, the form and its text kept.
    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.key_form.as_mut().filter(|form| !form.saving) else {
            return;
        };
        let key = form.field.read(cx).value().trim().to_owned();
        if key.is_empty() {
            return;
        }
        form.saving = true;
        self.writes.push_back(Write::Save(form.id, key));
        self.run_writes(window, cx);
    }

    /// Queues deleting the keychain's key.
    fn clear_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.writes.push_back(Write::Clear);
        self.run_writes(window, cx);
    }

    /// Starts the oldest queued write unless one is under way. Each ends
    /// by reading the key again and starting the next.
    fn run_writes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        let Some(write) = self.writes.pop_front() else {
            return;
        };
        let (store, service) = (KeySource::of(cx).store, key_service());
        // The form a save was made from, which only it may change.
        let from = match &write {
            Write::Save(id, _) => Some(*id),
            Write::Clear => None,
        };
        let run = cx.background_spawn(async move {
            match write {
                Write::Save(_, key) => store.set(&service, KEY_ACCOUNT, &key),
                Write::Clear => store.delete(&service, KEY_ACCOUNT),
            }
        });
        self.writing = Some(cx.spawn_in(window, async move |this, cx| {
            let result = run.await;
            this.update_in(cx, |this, window, cx| {
                this.writing = None;
                let owns = |form: &KeyForm| Some(form.id) == from;
                match result {
                    Ok(()) => {
                        if (this.key_form.as_ref()).is_some_and(owns) {
                            this.close_key_form(window, cx);
                        }
                    }
                    Err(error) => {
                        let saving = from.is_some();
                        if let Some(form) = this.key_form.as_mut().filter(|form| owns(form)) {
                            form.saving = false;
                        }
                        toast::show(
                            cx,
                            Toast::error(match saving {
                                true => {
                                    tr!("workbench-chat-cant-save-key", error = error.to_string())
                                        .to_string()
                                }
                                false => {
                                    tr!("workbench-chat-cant-clear-key", error = error.to_string())
                                        .to_string()
                                }
                            }),
                        );
                    }
                }
                this.reload_key(cx);
                this.run_writes(window, cx);
            })
            .ok();
        }));
    }

    /// Escape closes the key form.
    fn on_form_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.close_key_form(window, cx);
            cx.stop_propagation();
        }
    }

    /// The key form: the field, Save and Cancel, and where the key goes.
    fn render_key_form(
        &self,
        form: &KeyForm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let _ = window;
        let ui = ui_theme(cx);
        let env_wins = (KeySource::of(cx).env).is_some_and(|key| !key.trim().is_empty());
        let note = |text: String| div().text_color(ui.muted_text).child(text);
        let save = cx.listener(|this, _, window, cx| this.save_key(window, cx));
        let cancel = cx.listener(|this, _, window, cx| this.close_key_form(window, cx));
        v_flex()
            .id("chat-key-form")
            .debug_selector(|| "chat-key-form".into())
            .size_full()
            .gap_2()
            .p_2()
            .on_key_down(cx.listener(Self::on_form_key))
            .child(div().child(tr!("workbench-chat-key-placeholder").to_string()))
            .child(form.field.clone())
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(verbatim!("chat-key-save"), text!("workbench-chat-save"))
                            .small()
                            .debug_selector(|| "chat-key-save".into())
                            .on_click(save),
                    )
                    .child(
                        Button::new(verbatim!("chat-key-cancel"), text!("workbench-chat-cancel"))
                            .small()
                            .debug_selector(|| "chat-key-cancel".into())
                            .on_click(cancel),
                    ),
            )
            .child(note(tr!("workbench-chat-key-note").to_string()))
            .children(env_wins.then(|| {
                note(tr!("workbench-chat-key-env-wins", variable = KEY_VARIABLE).to_string())
            }))
    }

    /// Continue, under the transcript, while the last turn ended at the
    /// round or time limit with its results not yet sent.
    fn render_continue(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let shown = self.key_form.is_none() && self.history.is_none() && !self.picker;
        if !shown || !self.tool_loop.read(cx).can_continue(cx) {
            return None;
        }
        let ui = ui_theme(cx);
        let go_on = cx.listener(|this, _, _, cx| {
            (this.tool_loop).update(cx, |tool_loop, cx| tool_loop.continue_turn(cx));
        });
        Some(
            h_flex()
                .gap_2()
                .px_2()
                .py_1()
                .items_center()
                .border_t_1()
                .border_color(ui.border)
                .child(
                    div()
                        .flex_1()
                        .text_color(ui.muted_text)
                        .child(tr!("workbench-chat-continue-note").to_string()),
                )
                .child(
                    Button::new(verbatim!("chat-continue"), text!("workbench-chat-continue"))
                        .small()
                        .debug_selector(|| "chat-continue".into())
                        .on_click(go_on),
                ),
        )
    }

    /// History: the chats, newest first, each a button that opens it.
    fn render_history(&self, rows: &[HistoryRow], cx: &mut Context<Self>) -> impl IntoElement {
        let ui = ui_theme(cx);
        let list = v_flex()
            .id("chat-history-list")
            .debug_selector(|| "chat-history-list".into())
            .size_full()
            .gap_1()
            .p_2()
            .overflow_y_scroll();
        if rows.is_empty() {
            return list.child(
                div()
                    .text_color(ui.muted_text)
                    .child(tr!("workbench-chat-no-chats").to_string()),
            );
        }
        list.children(rows.iter().enumerate().map(|(i, row)| {
            let id = row.id;
            let open =
                cx.listener(move |this, _, window, cx| this.open_history_chat(id, window, cx));
            Button::new((verbatim!("chat-history-row"), i), row.label())
                .small()
                .ghost()
                .debug_selector(move || format!("chat-history-row-{i}"))
                .on_click(open)
        }))
    }

    /// The model picker: the models, then the efforts, each a button that
    /// picks it, the chat's own marked.
    fn render_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = ui_theme(cx);
        let conversation = self.view.read(cx).conversation();
        let choices = picker_choices(conversation);
        let (model_now, effort_now) = (conversation.model.clone(), conversation.effort);
        let heading = |label: Text| {
            div()
                .px_1()
                .pt_1()
                .text_color(ui.muted_text)
                .child(label.resolve())
        };
        let mark = |button: Button, label: String, current: bool| {
            if current {
                button
                    .icon(fe_ui::Icon::Check)
                    .name(tr!("workbench-chat-picker-current", name = label).to_string())
            } else {
                button
            }
        };
        let models = choices.models.into_iter().enumerate().map(|(i, model)| {
            let label = fe_config::chat_models::label(&model).to_owned();
            let current = model == model_now;
            let pick = cx.listener(move |this, _, window, cx| {
                this.pick(Pick::Model(model.clone()), window, cx);
            });
            let button = Button::new(
                (verbatim!("chat-model-row"), i),
                Text::verbatim(label.clone()),
            )
            .small()
            .ghost()
            .debug_selector(move || format!("{}-{i}", verbatim!("chat-model-row")))
            .on_click(pick);
            mark(button, label, current)
        });
        let takes_effort = fe_config::chat_models::takes_effort(&model_now);
        let efforts = choices.efforts.into_iter().enumerate().map(|(i, effort)| {
            let label = effort_label(effort);
            let current = effort == effort_now && takes_effort;
            let pick = cx.listener(move |this, _, window, cx| {
                this.pick(Pick::Effort(effort), window, cx);
            });
            let button = Button::new((verbatim!("chat-effort-row"), i), label.clone())
                .small()
                .ghost()
                .debug_selector(move || format!("{}-{i}", verbatim!("chat-effort-row")))
                .disabled(!takes_effort)
                .on_click(pick);
            mark(button, label.resolve().to_string(), current)
        });
        v_flex()
            .id("chat-picker-list")
            .debug_selector(|| "chat-picker-list".into())
            .size_full()
            .gap_1()
            .p_2()
            .overflow_y_scroll()
            .child(heading(text!("workbench-chat-picker-model")))
            .children(models)
            .child(heading(text!("workbench-chat-picker-effort")))
            .children(efforts)
    }

    /// Shows or closes the model picker, in place of the chat.
    fn toggle_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = !self.picker;
        if self.picker {
            (self.history, self.listing) = (None, None);
        }
        cx.notify();
    }

    /// Picks a model or effort for the chat's next turn, closes the picker
    /// and gives the composer focus.
    fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.view.update(cx, |view, cx| match pick {
            Pick::Model(model) => view.set_model(model, cx),
            Pick::Effort(effort) => view.set_effort(effort, cx),
        });
        // A pick is the user's own activity: a restore still pending must
        // not replace the chat they picked for, and a chat with turns keeps
        // the pick through the store as a finished turn does.
        (self.restoring, self.restored) = (None, true);
        self.remember_chat(cx);
        self.picker = false;
        let focus = self.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Replaces the chat with a new one, from the settings now.
    fn start_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_chat(None, window, cx);
    }

    /// Replaces the chat with `conversation`, or a new one with the agent
    /// last used where it's offered, and closes History.
    fn show_chat(
        &mut self,
        conversation: Option<Conversation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if conversation.is_none() && self.choice == ChatKind::Acp && self.agent_available(cx) {
            return self.show_agent_chat(None, window, cx);
        }
        self.close_agent(cx);
        self.show_view(conversation, false, window, cx);
    }

    /// Replaces the view with one of `conversation`, or a new one, hosted
    /// or not, and closes History.
    fn show_view(
        &mut self,
        conversation: Option<Conversation>,
        hosted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.views_made += 1;
        let folder = self.current_folder(cx);
        self.adopt(folder, cx);
        // The list's buttons or the old composer had focus: the new view's
        // composer takes it.
        let refocus = self.history.is_some()
            || self.picker
            || self.view.focus_handle(cx).contains_focused(window, cx);
        self.history = None;
        self.picker = false;
        self.listing = None;
        // The chat replaced ends its turn as Stop would, its work killed or
        // cancelled, and still hands its proposals in.
        (self.tool_loop).update(cx, |tool_loop, cx| tool_loop.shut_down(cx));
        let (view, tool_loop, options, subscriptions) =
            Self::chat_view(self.notice, conversation, hosted, &self.grants, window, cx);
        (self.view, self.tool_loop, self.options, self._view) =
            (view, tool_loop, options, subscriptions);
        if let Some(workbench) = self.workbench() {
            (self.tool_loop).update(cx, |tool_loop, cx| tool_loop.attach(&workbench, cx));
        }
        // The old view's stopped reply tells nothing now.
        self.end_lane_turn(cx);
        self.applies.new_chat();
        self.apply_key(cx);
        self.gather_soon(cx);
        if refocus {
            let focus = self.focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// Gathers the context once the current update's out, as the workbench
    /// or the active editor changed: at most once an update.
    fn gather_soon(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.gathering, true) {
            return;
        }
        let panel = cx.weak_entity();
        cx.defer(move |cx| {
            (panel.update(cx, |panel, cx| {
                panel.gathering = false;
                panel.gather(cx);
            }))
            .ok();
        });
    }

    /// Follows the active editor, and while the panel shows gives the view
    /// the context gathered now. Nothing comes from the active file until
    /// its real path is vetted for its text as it is: until then the view
    /// keeps what it had from the same file, or has none from a file newly
    /// active.
    fn gather(&mut self, cx: &mut Context<Self>) {
        let Some(workbench) = self.workbench() else {
            return;
        };
        let editor = workbench.read(cx).active_editor(cx).cloned();
        let id = editor.as_ref().map(Entity::entity_id);
        if self.watched.as_ref().map(|(watched, _)| *watched) != id {
            self.watched = editor.map(|editor| {
                let changed = cx.observe(&editor, |this, _, cx| this.gather_soon(cx));
                (editor.entity_id(), changed)
            });
        }
        if !workbench.read(cx).tool_shown(DockPanel::Chat.id(), cx) {
            return;
        }
        let active = ActiveFile::of(workbench.read(cx), self.generation, cx);
        let Some(active) = active else {
            // No file to vet.
            (self.vetted, self.vetting) = (None, None);
            return self.set_context(None, cx);
        };
        if self.vetted.as_ref() == Some(&active) {
            // Vetted as it is: a selection moved.
            self.vetting = None;
            return self.set_context(Some(&active.path), cx);
        }
        // Nothing from it until it's vetted as it is now.
        self.vetted = None;
        self.set_context(None, cx);
        let (root, path) = (active.root.clone(), active.path.clone());
        // Its path, resolved, past the deny list, and its text from the
        // file there.
        let stamp = active.disk;
        let vet = cx.background_spawn(async move {
            root.is_some_and(|root| {
                chat_context::vet_text(&root, &path, stamp.as_ref(), || {}).is_ok()
            })
        });
        self.vetting = Some(cx.spawn(async move |panel, cx| {
            let passed = vet.await;
            (panel.update(cx, |panel, cx| {
                let Some(workbench) = panel.workbench() else {
                    return;
                };
                // Changed meanwhile: vetted again.
                let now = ActiveFile::of(workbench.read(cx), panel.generation, cx);
                if now.as_ref() != Some(&active) {
                    return panel.gather_soon(cx);
                }
                panel.vetted = passed.then_some(active);
                let vetted = panel.vetted.as_ref().map(|vetted| vetted.path.clone());
                panel.set_context(vetted.as_deref(), cx);
            }))
            .ok();
        }));
    }

    /// Follows `workbench`'s context: gathers again as it changes, and as
    /// its root or trust does.
    fn follow(&mut self, workbench: &Entity<Workbench>, cx: &mut Context<Self>) {
        self.workbench = Some(workbench.downgrade());
        (self.tool_loop).update(cx, |tool_loop, cx| tool_loop.attach(workbench, cx));
        let folder = self.track_current(cx);
        self.adopt(folder, cx);
        self._workbench = vec![
            cx.observe(workbench, |this, _, cx| this.gather_soon(cx)),
            cx.subscribe(workbench, |this, _, _: &RootChanged, cx| {
                this.root_changed(cx)
            }),
            cx.subscribe(workbench, |this, _, _: &TrustChanged, cx| {
                this.root_changed(cx)
            }),
        ];
        self.gather_soon(cx);
        self.restore(cx);
    }

    /// The workbench followed, if it's still there.
    fn workbench(&self) -> Option<Entity<Workbench>> {
        self.workbench.as_ref().and_then(WeakEntity::upgrade)
    }

    /// The root, or its trust, changed: nothing vetted before stands, and
    /// what the view has is cut to what the root's trust allows at once,
    /// whether the panel shows or not, before the active file is vetted
    /// again.
    fn root_changed(&mut self, cx: &mut Context<Self>) {
        // First of all: a chat's tools are withdrawn, and a turn under way
        // ends, before anything gathered under the old root or trust lands.
        (self.tool_loop).update(cx, |tool_loop, cx| tool_loop.folder_changed(cx));
        self.generation += 1;
        self.pending_send = None;
        // What the user attached under the old root or trust goes, being
        // read or not, and no retry sends what was sent under them.
        let generation = self.generation;
        self.view.update(cx, |view, cx| {
            view.clear_attachments(cx);
            view.set_authorization(generation);
        });
        // Nor is a block applied, or a link opened, that was asked for
        // under them.
        self.applies.stale();
        (self.vetted, self.vetting) = (None, None);
        self.set_context(None, cx);
        self.gather(cx);
        // What was being read for the old root or trust doesn't show.
        (self.history, self.listing, self.restoring) = (None, None, None);
        self.picker = false;
        let folder = self.track_current(cx);
        if folder != self.home {
            if self.view.read(cx).conversation().turns.is_empty() {
                self.adopt(folder, cx);
            } else {
                // The chat in view is another folder's: it is written out
                // under its own once, whatever was asked before is
                // refused, and this folder's newest opens in its place.
                self.depart(cx);
                let handle = self.window;
                cx.spawn(async move |panel, cx| {
                    cx.update_window(handle, |_, window, cx| {
                        panel
                            .update(cx, |panel, cx| {
                                panel.show_chat(None, window, cx);
                                panel.restored = false;
                                panel.restore(cx);
                            })
                            .ok();
                    })
                    .ok();
                })
                .detach();
                return;
            }
        }
        if self.view.read(cx).conversation().turns.is_empty() {
            self.restored = false;
            if self.agent.is_some() && !self.agent_available(cx) {
                let handle = self.window;
                cx.spawn(async move |panel, cx| {
                    cx.update_window(handle, |_, window, cx| {
                        (panel.update(cx, |panel, cx| panel.show_chat(None, window, cx))).ok();
                    })
                    .ok();
                })
                .detach();
            }
        }
        self.restore(cx);
    }

    /// Gives the view the context gathered now, from the active file only
    /// if it's at `vetted`.
    fn set_context(&mut self, vetted: Option<&Path>, cx: &mut Context<Self>) {
        let Some(workbench) = self.workbench() else {
            return;
        };
        let items = chat_context::gather(workbench.read(cx), &self.grants, vetted, cx);
        // A turn sent with the chip the view has now keeps it.
        self.note_turns(cx);
        self.note_chip(&items, workbench.read(cx), cx);
        self.view.update(cx, |view, cx| view.set_context(items, cx));
    }

    /// Reads the key again: the environment's at once, else the keychain's
    /// on the background executor, the key in use kept until it's read.
    pub(crate) fn reload_key(&mut self, cx: &mut Context<Self>) {
        self.key_read = true;
        let source = KeySource::of(cx);
        if let Some(key) = source.env.filter(|key| !key.trim().is_empty()) {
            self.reading = None;
            self.set_key(Some((KeyOrigin::Environment, ApiKey::new(key))), cx);
            return;
        }
        let (store, service) = (source.store, key_service());
        let read = cx.background_spawn(async move { store.get(&service, KEY_ACCOUNT) });
        let handle = self.window;
        self.reading = Some(cx.spawn(async move |this, cx| {
            let key = match read.await {
                Ok(secret) => secret.map(|secret| ApiKey::new(secret.into_string())),
                Err(error) => {
                    log::warn!("chat: couldn't read the API key from the keychain: {error}");
                    None
                }
            };
            let pending = this.update(cx, |this, cx| {
                this.reading = None;
                this.set_key(key.map(|key| (KeyOrigin::Keychain, key)), cx);
                this.pending_send.take()
            });
            // An ask waiting for the key decides now.
            if let Ok(Some((views, prompt))) = pending {
                cx.update_window(handle, |_, window, cx| {
                    (this.update(cx, |this, cx| {
                        // Still the chat that was asked.
                        if this.views_made != views {
                            return;
                        }
                        let trusted = this.workbench().is_some_and(|workbench| {
                            let workbench = workbench.read(cx);
                            workbench.root().is_none() || workbench.root_trusted()
                        });
                        this.finish_ask(&prompt, trusted, window, cx)
                    }))
                    .ok();
                })
                .ok();
            }
        }));
    }

    fn set_key(&mut self, key: Option<(KeyOrigin, ApiKey)>, cx: &mut Context<Self>) {
        self.key = key;
        self.apply_key(cx);
        cx.notify();
    }

    /// Gives the view the key's provider, or none.
    fn apply_key(&mut self, cx: &mut Context<Self>) {
        let provider = (self.key.as_ref()).map(|(_, key)| self.provider(key, cx));
        self.current = provider.clone();
        self.view
            .update(cx, |view, cx| view.set_provider(provider, cx));
    }

    /// Claude under `key`, through fe-net with the chat's grants.
    #[cfg(not(test))]
    fn provider(&self, key: &ApiKey, _: &App) -> Arc<dyn ChatProvider> {
        let provider = fe_chat_anthropic::AnthropicProvider::with_client(&self.grants, key.clone());
        Arc::new(provider.with_fallbacks(self.options.fallbacks))
    }

    /// The test's provider for `key`, or one with no replies.
    #[cfg(test)]
    fn provider(&self, key: &ApiKey, cx: &App) -> Arc<dyn ChatProvider> {
        match cx.try_global::<TestProviders>() {
            Some(TestProviders(factory)) => factory(key, self.options),
            None => Arc::new(ScriptedProvider::new([])),
        }
    }

    /// Makes the providers of keys from now on with `factory`.
    #[cfg(test)]
    pub(crate) fn set_provider_factory(cx: &mut App, factory: ProviderFactory) {
        cx.set_global(TestProviders(factory));
    }

    /// The header's note of where the key comes from.
    fn key_note(&self) -> Option<SharedString> {
        match self.key {
            Some((KeyOrigin::Environment, _)) => Some(
                tr!("workbench-chat-key-from-env", variable = KEY_VARIABLE)
                    .to_string()
                    .into(),
            ),
            _ => None,
        }
    }

    /// The shown conversation's id.
    pub(crate) fn conversation_id(&self, cx: &App) -> fe_chat::ChatId {
        self.view.read(cx).conversation().id
    }

    /// Sends `text` as the chat's next message, or as the next prompt of a
    /// Claude Agent chat; whether it went. The composer, with its draft,
    /// attachments and context choices, is left as it is.
    pub(crate) fn send_instruction(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let view = self.view.clone();
        view.update(cx, |view, cx| {
            kiln::with_cx(window, cx, |cx| view.send_instruction(text, cx))
        })
    }

    /// Whether the shown chat is the Claude Agent chat whose lane is `lane`.
    pub(crate) fn owns_lane(&self, lane: fe_editor::lane::LaneId, cx: &App) -> bool {
        (self.agent.as_ref()).is_some_and(|agent| agent.host.read(cx).lane(agent.id) == Some(lane))
    }

    /// A reply started streaming: a send, which starts lane 1's turn.
    fn note_send(&mut self, cx: &mut Context<Self>) {
        // A Claude Agent chat's turns are its own lane's.
        if self.in_turn || self.agent.is_some() || !self.view.read(cx).is_streaming() {
            return;
        }
        self.in_turn = true;
        self.choice = ChatKind::Api;
        self.lane_turn(LaneEvent::TurnStarted, cx);
    }

    /// The reply finished, failed or was stopped: lane 1's turn, if a send
    /// started one, ends.
    fn end_lane_turn(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.in_turn) {
            self.lane_turn(LaneEvent::TurnEnded, cx);
        }
    }

    /// Lane 1's turn starts or ends, once the current update's out, as the
    /// workbench may be in one.
    fn lane_turn(&self, event: LaneEvent, cx: &mut Context<Self>) {
        let Some(workbench) = self.workbench() else {
            return;
        };
        cx.defer(move |cx| {
            workbench.update(cx, |workbench, cx| {
                workbench.lane_turn(crate::lanes::chat_lane(), event, cx)
            });
        });
    }

    fn view_event(
        &mut self,
        _: &Entity<ChatView>,
        event: &ChatViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // Run once this event is out, as they may come back to the
            // panel.
            ChatViewEvent::SetKeyRequested => {
                window.defer(cx, |window, cx| run_command(SET_KEY_COMMAND, window, cx));
            }
            ChatViewEvent::SettingsRequested => {
                window.defer(cx, |window, cx| run_command(SETTINGS_COMMAND, window, cx));
            }
            ChatViewEvent::NoticeDismissed => self.dismiss_notice(cx),
            // Stopped in a Claude Agent chat: its agent's turn is cancelled,
            // and it's saved once that ends.
            ChatViewEvent::TurnFinished if self.agent.is_some() => self.stop_agent_turn(cx),
            ChatViewEvent::TurnFinished => {
                self.end_lane_turn(cx);
                self.remember_chat(cx);
            }
            ChatViewEvent::PromptRequested { turn, content } => {
                self.agent_prompt(*turn, content, cx);
            }
            ChatViewEvent::BlockedAction { action } => self.agent_action(*action, cx),
            // The tool loop runs them.
            ChatViewEvent::ToolCallsWaiting { .. } => {}
            ChatViewEvent::AttachFileRequested => {
                let panel = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    (panel.update(cx, |panel, cx| panel.pick_file(window, cx))).ok();
                });
            }
            ChatViewEvent::OpenPath { path, row } => {
                let (panel, path, row) = (cx.weak_entity(), path.clone(), *row);
                window.defer(cx, move |window, cx| {
                    (panel.update(cx, |panel, cx| {
                        if panel.agent.is_some() {
                            panel.open_agent_link(&path, row, window, cx)
                        } else {
                            panel.open_link(&path, row, window, cx)
                        }
                    }))
                    .ok();
                });
            }
            // A Claude Agent chat's changes are its lane's, reviewed there:
            // a reply's code blocks aren't applied as the API chat's.
            ChatViewEvent::ApplyBlock { .. } | ChatViewEvent::ReviewChanges { .. }
                if self.agent.is_some() => {}
            ChatViewEvent::ApplyBlock { turn, block } => {
                let (panel, turn, block) = (cx.weak_entity(), *turn, *block);
                window.defer(cx, move |window, cx| {
                    (panel.update(cx, |panel, cx| panel.apply_block(turn, block, window, cx))).ok();
                });
            }
            ChatViewEvent::ReviewChanges { turn } => {
                let (panel, turn) = (cx.weak_entity(), *turn);
                window.defer(cx, move |window, cx| {
                    (panel.update(cx, |panel, cx| panel.review_turn(turn, window, cx))).ok();
                });
            }
        }
    }

    /// Remembers the notice was dismissed, for this panel's new chats and
    /// for the panels made from now on.
    fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = false;
        let Some(file) = notice_file(cx) else {
            return;
        };
        cx.background_spawn(async move {
            if let Err(error) = write_notice_seen(&file) {
                log::warn!("chat: couldn't write {}: {error}", file.display());
            }
        })
        .detach();
    }
}

/// The shown chat's Claude Agent side, when it is a Claude Agent chat (the
/// agents record, § 5): its session in the window's [`AcpHost`], its
/// transcript as shown, and the header picker's options.
struct AgentChat {
    id: ChatId,
    /// Which showing of a Claude Agent chat this is (`agents_made`): the
    /// answers of its operations land only while it's still shown.
    epoch: u64,
    host: Entity<AcpHost>,
    transcript: AcpTranscript,
    /// Once its session opened or was resumed.
    session: Option<SessionId>,
    lane: Option<LaneId>,
    worktree: Option<PathBuf>,
    /// The title the adapter gave it (`session_info_update`).
    title: Option<String>,
    options: Vec<SessionConfigOption>,
    modes: Option<SessionModeState>,
    /// The state shown in place of the send, and what its actions do; while
    /// none is, a stopped turn still ending shows Stopping.
    state: Option<AgentBlock>,
    /// While a saved chat's session loads: the record, and what the adapter
    /// replays, which replaces the transcript once it's loaded.
    resuming: Option<(AgentSaved, AcpTranscript)>,
    /// The turn under way, from its send until its prompt's response or
    /// refusal: updates and asks land in it, and no other send goes.
    turn: Option<AgentTurn>,
    /// The last configuration option pick's number, and the last mode
    /// pick's.
    option_picks: u64,
    mode_picks: u64,
    /// The numbers of the option pick and the mode pick whose answers last
    /// landed: an earlier pick's answer coming after doesn't.
    option_shown: u64,
    mode_shown: u64,
    /// Its opening, prompt, resume or Retry under way.
    task: Option<Task<()>>,
    /// The host's events.
    _host: Subscription,
}

/// A Claude Agent chat's turn under way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AgentTurn {
    /// The view's turn.
    index: usize,
    /// Stop was pressed: its prompt, if not sent yet, never is, and the
    /// turn ends with its cancellation.
    stopped: bool,
}

/// A § 4 state, or the resume's, shown in place of the composer's send.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AgentBlock {
    State(AgentState),
    /// The folder's trust was withdrawn.
    Untrusted,
    /// The saved session is loading.
    Resuming,
    /// Stop was pressed and the turn's cancellation hasn't ended it yet.
    Stopping,
    /// The saved session can't be loaded: the transcript stays, read-only.
    CantResume {
        details: Option<String>,
    },
}

/// An action of an [`AgentBlock`], in the order its buttons show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockAction {
    /// Copies the command the state names.
    Copy(&'static str),
    Retry,
}

/// The command "Adapter not installed" names (record § 4).
const INSTALL_ADAPTER: &str = verbatim!("npm install -g @agentclientprotocol/claude-agent-acp");

/// The command "Not logged in" names.
const LOG_IN: &str = verbatim!("claude /login");

/// The file whose presence says the Claude Agent notice was dismissed, in
/// the state directory (record § 9).
const AGENT_NOTICE_SEEN: &str = "chats/agent-notice-seen";

/// The modes the picker offers for Claude Agent (record § 3): never
/// `bypassPermissions`.
const AGENT_MODES: [&str; 3] = ["default", "acceptEdits", "plan"];

/// The configuration option a picker row sets: `model` or `effort`.
const MODEL_OPTION: &str = "model";
const EFFORT_OPTION: &str = "effort";

impl AgentBlock {
    /// What it says, and what more there is to know.
    fn text(&self) -> (String, Option<String>) {
        let lines = |lines: &[String]| (!lines.is_empty()).then(|| lines.join("\n"));
        let (text, details) = match self {
            AgentBlock::State(state) => match state {
                AgentState::AdapterNotInstalled => {
                    (tr!("workbench-chat-agent-adapter-missing"), None)
                }
                AgentState::ClaudeNotInstalled => {
                    (tr!("workbench-chat-agent-claude-missing"), None)
                }
                AgentState::NotLoggedIn => (tr!("workbench-chat-agent-not-logged-in"), None),
                AgentState::AdapterTooOld { version } => {
                    (tr!("workbench-chat-agent-too-old"), version.clone())
                }
                AgentState::SandboxUnavailable { details } => (
                    tr!("workbench-chat-agent-sandbox-unavailable"),
                    Some(details.clone()),
                ),
                AgentState::SandboxLoosened(loosened) => {
                    return (loosened.to_string(), None);
                }
                AgentState::NotAGitRepository => (tr!("workbench-chat-agent-not-git"), None),
                AgentState::Disconnected { stderr } => {
                    (tr!("workbench-chat-agent-disconnected"), lines(stderr))
                }
                AgentState::Failed { details } => {
                    (tr!("workbench-chat-agent-failed"), Some(details.clone()))
                }
            },
            AgentBlock::Untrusted => (tr!("workbench-chat-agent-untrusted"), None),
            AgentBlock::Resuming => (tr!("workbench-chat-agent-resuming"), None),
            AgentBlock::Stopping => (tr!("workbench-chat-agent-stopping"), None),
            AgentBlock::CantResume { details } => {
                (tr!("workbench-chat-agent-cant-resume"), details.clone())
            }
        };
        (text.to_string(), details)
    }

    /// Its buttons, as § 4 gives them.
    fn actions(&self) -> Vec<BlockAction> {
        match self {
            AgentBlock::State(AgentState::AdapterNotInstalled) => {
                vec![BlockAction::Copy(INSTALL_ADAPTER), BlockAction::Retry]
            }
            AgentBlock::State(AgentState::NotLoggedIn) => {
                vec![BlockAction::Copy(LOG_IN), BlockAction::Retry]
            }
            AgentBlock::State(
                AgentState::Disconnected { .. }
                | AgentState::SandboxLoosened(_)
                | AgentState::Failed { .. },
            ) => vec![BlockAction::Retry],
            _ => Vec::new(),
        }
    }
}

impl BlockAction {
    fn label(self) -> Text {
        match self {
            BlockAction::Copy(_) => text!("workbench-chat-agent-copy-command"),
            BlockAction::Retry => text!("workbench-chat-agent-retry"),
        }
    }
}

/// A picker row for Claude Agent: a configuration option's value, or a
/// mode.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AgentPick {
    Option {
        config: SessionConfigId,
        value: SessionConfigValueId,
    },
    Mode(SessionModeId),
}

/// The option of `options` with id `id`, or else in `category`.
fn option_of<'a>(
    options: &'a [SessionConfigOption],
    id: &str,
    category: SessionConfigOptionCategory,
) -> Option<&'a SessionConfigOption> {
    (options.iter().find(|option| &*option.id.0 == id))
        .or_else(|| (options.iter()).find(|option| option.category.as_ref() == Some(&category)))
}

/// A select option's values as `(value, name)`, groups flattened, and its
/// current value.
fn select_values(
    option: &SessionConfigOption,
) -> (
    Vec<(SessionConfigValueId, String)>,
    Option<SessionConfigValueId>,
) {
    let SessionConfigKind::Select(select) = &option.kind else {
        return (Vec::new(), None);
    };
    let values = match &select.options {
        SessionConfigSelectOptions::Ungrouped(values) => values.clone(),
        SessionConfigSelectOptions::Grouped(groups) => (groups.iter())
            .flat_map(|group| group.options.clone())
            .collect(),
        _ => Vec::new(),
    };
    let values = (values.into_iter())
        .map(|value| (value.value, value.name))
        .collect();
    (values, Some(select.current_value.clone()))
}

/// The name of `option`'s current value.
fn current_name(option: &SessionConfigOption) -> Option<String> {
    let (values, current) = select_values(option);
    let current = current?;
    (values.into_iter())
        .find(|(value, _)| *value == current)
        .map(|(_, name)| name)
}

/// What the picker offers a Claude Agent chat: the adapter's model and
/// effort values, then the three modes it may run in, each with its label
/// and whether it's the chat's now.
fn agent_picker_rows(
    options: &[SessionConfigOption],
    modes: Option<&SessionModeState>,
) -> Vec<(AgentPickKind, String, bool, AgentPick)> {
    let mut rows = Vec::new();
    let options_of = |id: &str, category, kind: AgentPickKind, rows: &mut Vec<_>| {
        let Some(option) = option_of(options, id, category) else {
            return;
        };
        let (values, current) = select_values(option);
        for (value, name) in values {
            let now = current.as_ref() == Some(&value);
            let pick = AgentPick::Option {
                config: option.id.clone(),
                value,
            };
            rows.push((kind, name, now, pick));
        }
    };
    options_of(
        MODEL_OPTION,
        SessionConfigOptionCategory::Model,
        AgentPickKind::Model,
        &mut rows,
    );
    options_of(
        EFFORT_OPTION,
        SessionConfigOptionCategory::ThoughtLevel,
        AgentPickKind::Effort,
        &mut rows,
    );
    if let Some(modes) = modes {
        for id in AGENT_MODES {
            let Some(mode) = (modes.available_modes.iter()).find(|mode| &*mode.id.0 == id) else {
                continue;
            };
            let now = modes.current_mode_id == mode.id;
            rows.push((
                AgentPickKind::Mode,
                mode.name.clone(),
                now,
                AgentPick::Mode(mode.id.clone()),
            ));
        }
    }
    rows
}

/// Which section of the picker a Claude Agent row is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AgentPickKind {
    Model,
    Effort,
    Mode,
}

/// The picker button's label for a Claude Agent chat: its model and
/// effort as the adapter names them, or the agent's name before its
/// session gave any.
fn agent_picker_label(options: &[SessionConfigOption]) -> Text {
    let model =
        option_of(options, MODEL_OPTION, SessionConfigOptionCategory::Model).and_then(current_name);
    let effort = option_of(
        options,
        EFFORT_OPTION,
        SessionConfigOptionCategory::ThoughtLevel,
    )
    .and_then(current_name);
    match (model, effort) {
        (Some(model), Some(effort)) => {
            text!(
                "workbench-chat-model-effort",
                model = model,
                effort = effort
            )
        }
        (Some(model), None) => Text::verbatim(model),
        _ => text!("workbench-chat-agent-claude"),
    }
}

/// `<state_dir>/chats/agent-notice-seen`, as [`notice_file`] is made.
fn agent_notice_file(cx: &App) -> Option<PathBuf> {
    Some(state_dir(cx)?.join(AGENT_NOTICE_SEEN))
}

/// Claude Agent chats in the panel (the agents record, §§ 4, 5 and 9).
impl ChatPanel {
    /// Whether Claude Agent is offered: the root is trusted and in a git
    /// repository.
    fn agent_available(&self, cx: &App) -> bool {
        self.workbench().is_some_and(|workbench| {
            let workbench = workbench.read(cx);
            workbench.root_trusted() && workbench.root().is_some_and(in_git_repository)
        })
    }

    /// The shown chat's agent.
    fn shown_kind(&self) -> ChatKind {
        if self.agent.is_some() {
            ChatKind::Acp
        } else {
            ChatKind::Api
        }
    }

    /// The header's Agent choice: an empty chat switches to the other
    /// agent, Claude Agent only where it is offered; a chat once sent keeps
    /// its own.
    fn toggle_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.view.read(cx).conversation().turns.is_empty() {
            return;
        }
        self.choice = match self.shown_kind() {
            ChatKind::Acp => ChatKind::Api,
            ChatKind::Api if self.agent_available(cx) => ChatKind::Acp,
            ChatKind::Api => return,
        };
        self.start_chat(window, cx);
        let focus = self.focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// Shows a Claude Agent chat: a new one, or `saved` at `revision`,
    /// whose transcript shows at once while its session loads.
    fn show_agent_chat(
        &mut self,
        saved: Option<(AcpChat, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workbench) = self.workbench() else {
            return self.show_view(None, false, window, cx);
        };
        self.close_agent(cx);
        self.choice = ChatKind::Acp;
        self.agents_made += 1;
        let host = AcpHost::of(&workbench, cx);
        let (id, transcript, title) = match &saved {
            Some((record, _)) => (
                record.id,
                AcpTranscript::from_saved(&record.transcript),
                Some(record.title.clone()),
            ),
            None => (ChatId::new(), AcpTranscript::default(), None),
        };
        let mut conversation = transcript.conversation();
        conversation.id = id;
        if let Some(title) = &title {
            conversation.title = title.clone();
        }
        self.show_view(Some(conversation), true, window, cx);
        let worktree = saved.as_ref().map(|(record, _)| record.worktree.clone());
        if let Some(worktree) = &worktree {
            self.set_rows(&transcript, worktree, cx);
        }
        let events = cx.subscribe(&host, |panel, _, event: &AcpHostEvent, cx| {
            panel.host_event(event, cx)
        });
        let saved_lane = saved.as_ref().and_then(|(record, revision)| {
            let lane = LaneId::from_number(record.lane)?;
            self.bases.insert(id, SaveState::new(*revision));
            self.acked_agent.insert(id, record.clone());
            Some(AgentSaved {
                session: SessionId::new(record.session.as_str()),
                lane,
                worktree: record.worktree.clone(),
            })
        });
        self.agent = Some(AgentChat {
            id,
            epoch: self.agents_made,
            host,
            transcript,
            session: None,
            lane: None,
            worktree,
            title,
            options: Vec::new(),
            modes: None,
            state: None,
            resuming: None,
            turn: None,
            option_picks: 0,
            mode_picks: 0,
            option_shown: 0,
            mode_shown: 0,
            task: None,
            _host: events,
        });
        match (saved, saved_lane) {
            (Some(_), Some(saved)) => self.resume_agent(saved, cx),
            (Some(_), None) => self.block_agent(Some(AgentBlock::CantResume { details: None }), cx),
            (None, _) => {}
        }
    }

    /// Sets each turn's rows and plan from `transcript`, as they showed.
    fn set_rows(&mut self, transcript: &AcpTranscript, worktree: &Path, cx: &mut Context<Self>) {
        let rows = transcript.rows(worktree);
        self.view.update(cx, |view, cx| {
            for (turn, (rows, plan)) in rows.into_iter().enumerate() {
                for row in rows {
                    view.set_tool_row(turn, row, cx);
                }
                view.set_plan(turn, plan, cx);
            }
        });
    }

    /// Loads the saved chat's session again, its transcript showing
    /// meanwhile, read-only; what the adapter replays replaces it once
    /// loaded.
    fn resume_agent(&mut self, saved: AgentSaved, cx: &mut Context<Self>) {
        let Some(agent) = &mut self.agent else {
            return;
        };
        let (chat, host, epoch) = (agent.id, agent.host.clone(), agent.epoch);
        agent.resuming = Some((saved.clone(), AcpTranscript::replay()));
        let resumed = host.update(cx, |host, cx| host.resume_chat(chat, saved, cx));
        let handle = self.window;
        let task = cx.spawn(async move |panel, cx| {
            let result = resumed.await;
            cx.update_window(handle, |_, window, cx| {
                (panel.update(cx, |panel, cx| {
                    panel.agent_resumed(epoch, result, window, cx)
                }))
                .ok();
            })
            .ok();
        });
        if let Some(agent) = &mut self.agent {
            agent.task = Some(task);
        }
        self.block_agent(Some(AgentBlock::Resuming), cx);
    }

    /// The saved chat's session loaded, or couldn't be: on a load, the
    /// adapter's replay, all of it delivered (the host's barrier), replaces
    /// the transcript, even when empty, before anything can be sent.
    fn agent_resumed(
        &mut self,
        epoch: u64,
        result: Result<SessionId, AgentState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self.agent.as_mut().filter(|agent| agent.epoch == epoch) else {
            return;
        };
        agent.task = None;
        let Some((saved, mut replay)) = agent.resuming.take() else {
            return;
        };
        match result {
            Ok(session) => {
                agent.session = Some(session);
                agent.lane = Some(saved.lane);
                agent.worktree = Some(saved.worktree.clone());
                replay.end_replay();
                agent.transcript = replay;
                agent.state = None;
                self.replace_transcript(window, cx);
            }
            // The transcript stays, read-only.
            Err(AgentState::Failed { details }) => {
                self.block_agent(
                    Some(AgentBlock::CantResume {
                        details: Some(details),
                    }),
                    cx,
                );
            }
            Err(state) => {
                agent.resuming = Some((saved, AcpTranscript::replay()));
                self.block_agent(Some(AgentBlock::State(state)), cx);
            }
        }
    }

    /// Shows the Claude Agent chat's transcript in place of the one shown,
    /// the composer's draft and the state in place of the send kept.
    fn replace_transcript(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(agent) = &self.agent else {
            return;
        };
        let (transcript, block) = (agent.transcript.clone(), agent.state.clone());
        let worktree = agent.worktree.clone().unwrap_or_default();
        let shown = self.view.read(cx).conversation();
        let mut conversation = transcript.conversation();
        conversation.id = shown.id;
        conversation.title = (agent.title.clone()).unwrap_or_else(|| shown.title.clone());
        let draft = self.view.read(cx).composer_text(cx);
        self.show_view(Some(conversation), true, window, cx);
        self.set_rows(&transcript, &worktree, cx);
        self.view
            .update(cx, |view, cx| view.set_composer_text(&draft, cx));
        self.block_agent(block, cx);
    }

    /// Shows `block` in place of the send, or takes it away.
    fn block_agent(&mut self, block: Option<AgentBlock>, cx: &mut Context<Self>) {
        let Some(agent) = &mut self.agent else {
            return;
        };
        agent.state = block;
        self.show_block(cx);
    }

    /// Shows the chat's state in place of the send, or, with none, Stopping
    /// while a stopped turn is still ending: no send goes until it ended.
    fn show_block(&mut self, cx: &mut Context<Self>) {
        let Some(agent) = &self.agent else {
            return;
        };
        let stopping = (agent.turn).is_some_and(|turn| turn.stopped);
        let block = (agent.state.clone()).or_else(|| stopping.then_some(AgentBlock::Stopping));
        self.view.update(cx, |view, cx| match block {
            Some(block) => {
                let (text, details) = block.text();
                let actions = block
                    .actions()
                    .into_iter()
                    .map(BlockAction::label)
                    .collect();
                view.block_send(text, details, actions, cx);
            }
            None => view.unblock_send(cx),
        });
    }

    /// The user pressed action `action` of the state shown. Retry tries
    /// again what was refused: the resume; the session's opening; or, with
    /// a session, the adapter and Claude Code's settings, checked again
    /// ([`AcpHost::recheck`]). The state stays until that passes.
    fn agent_action(&mut self, action: usize, cx: &mut Context<Self>) {
        let Some(agent) = &mut self.agent else {
            return;
        };
        let Some(block) = &agent.state else {
            return;
        };
        match block.actions().get(action) {
            Some(BlockAction::Copy(command)) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string((*command).to_owned()));
            }
            Some(BlockAction::Retry) => {
                // Not over an opening, a turn or a check under way: its end
                // is still to come, and sends stay blocked until it has.
                if agent.turn.is_some() || agent.task.is_some() {
                    log::debug!("Claude Agent: Retry waits for what's under way");
                    return;
                }
                if let Some((saved, _)) = agent.resuming.take() {
                    return self.resume_agent(saved, cx);
                }
                let (chat, host, epoch) = (agent.id, agent.host.clone(), agent.epoch);
                let opened = agent.session.is_some();
                let task = if opened {
                    let checked = host.update(cx, |host, cx| host.recheck(chat, cx));
                    cx.spawn(async move |panel, cx| {
                        let checked = checked.await.map(|()| None);
                        (panel.update(cx, |panel, cx| panel.agent_rechecked(epoch, checked, cx)))
                            .ok();
                    })
                } else {
                    let started = host.update(cx, |host, cx| host.start_chat(chat, cx));
                    cx.spawn(async move |panel, cx| {
                        let started = started.await.map(Some);
                        (panel.update(cx, |panel, cx| panel.agent_rechecked(epoch, started, cx)))
                            .ok();
                    })
                };
                if let Some(agent) = &mut self.agent {
                    agent.task = Some(task);
                }
            }
            None => {}
        }
    }

    /// Retry's check passed, opening the session if it had none, or failed
    /// with the state that still refuses it.
    fn agent_rechecked(
        &mut self,
        epoch: u64,
        checked: Result<Option<SessionId>, AgentState>,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self.agent.as_mut().filter(|agent| agent.epoch == epoch) else {
            return;
        };
        agent.task = None;
        match checked {
            Ok(session) => {
                if let Some(session) = session {
                    agent.lane = agent.host.read(cx).lane(agent.id);
                    agent.worktree = agent.host.read(cx).worktree(agent.id);
                    agent.session = Some(session);
                }
                self.block_agent(None, cx);
            }
            Err(state) => self.block_agent(Some(AgentBlock::State(state)), cx),
        }
    }

    /// The user sent `content` as the Claude Agent chat's turn `turn`: its
    /// session opened first if it has none, then the prompt; the turn ends
    /// with the prompt's response.
    fn agent_prompt(&mut self, turn: usize, content: &[serde_json::Value], cx: &mut Context<Self>) {
        let attachments = (self.view.read(cx).conversation().turns.get(turn))
            .map(|turn| turn.attachments.clone())
            .unwrap_or_default();
        let Some(agent) = &mut self.agent else {
            return;
        };
        // The view sends only while nothing's in its send's place, and a
        // turn under way has Stopping there once stopped.
        if agent.turn.is_some() {
            log::warn!("Claude Agent: a send while turn {turn} is under way");
            return;
        }
        self.choice = ChatKind::Acp;
        let texts: Vec<String> = (content.iter())
            .filter_map(|block| block["text"].as_str().map(str::to_owned))
            .collect();
        let prompt = texts.last().cloned().unwrap_or_default();
        agent.transcript.begin_turn(prompt, attachments);
        agent.turn = Some(AgentTurn {
            index: turn,
            stopped: false,
        });
        let blocks: Vec<ContentBlock> = texts.into_iter().map(ContentBlock::from).collect();
        let (chat, host, epoch) = (agent.id, agent.host.clone(), agent.epoch);
        let opened = (agent.session.is_none())
            .then(|| host.update(cx, |host, cx| host.start_chat(chat, cx)));
        let task = cx.spawn(async move |panel, cx| {
            if let Some(opened) = opened {
                let opened = opened.await;
                let going = panel
                    .update(cx, |panel, cx| panel.agent_opened(epoch, opened, cx))
                    .unwrap_or(false);
                if !going {
                    return;
                }
            }
            let ended = host
                .update(cx, |host, cx| host.prompt(chat, blocks, cx))
                .await;
            panel
                .update(cx, |panel, cx| panel.agent_turn_ended(epoch, ended, cx))
                .ok();
        });
        if let Some(agent) = &mut self.agent {
            agent.task = Some(task);
        }
    }

    /// The chat's session opened, or was refused: whether its prompt goes.
    /// A turn stopped while it opened ends here, its prompt never sent.
    fn agent_opened(
        &mut self,
        epoch: u64,
        opened: Result<SessionId, AgentState>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(agent) = self.agent.as_mut().filter(|agent| agent.epoch == epoch) else {
            return false;
        };
        match opened {
            Ok(session) => {
                agent.lane = agent.host.read(cx).lane(agent.id);
                agent.worktree = agent.host.read(cx).worktree(agent.id);
                agent.session = Some(session);
                if agent.turn.is_some_and(|turn| turn.stopped) {
                    self.agent_turn_ended(epoch, Ok(StopReason::Cancelled), cx);
                    return false;
                }
                true
            }
            Err(state) => {
                self.agent_turn_ended(epoch, Err(state), cx);
                false
            }
        }
    }

    /// The chat's turn ended with its prompt's response, or was refused
    /// with a state: shown in place of the send, the prompt back in the
    /// composer unless it was stopped. Stopping gives way, and the chat is
    /// saved.
    fn agent_turn_ended(
        &mut self,
        epoch: u64,
        ended: Result<StopReason, AgentState>,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self.agent.as_mut().filter(|agent| agent.epoch == epoch) else {
            return;
        };
        agent.task = None;
        let stopped = agent.turn.take().is_some_and(|turn| turn.stopped);
        match ended {
            Ok(stop) => {
                let event = agent.transcript.finish(stop);
                self.view.update(cx, |view, cx| match event {
                    Some(event) => view.apply_reply(event, cx),
                    // Cancelled: the agent's side too, as a settings change
                    // does.
                    None => view.stop_turn(cx),
                });
                // Stopping, if it showed, gives way.
                self.show_block(cx);
            }
            Err(state) => {
                let block = AgentBlock::State(state);
                let event = agent.transcript.fail(block.text().0);
                let prompt = (!stopped)
                    .then(|| self.view.read(cx).conversation().turns.last())
                    .flatten()
                    .map(|turn| {
                        (turn.user_content.last())
                            .and_then(|block| block["text"].as_str())
                            .unwrap_or_default()
                            .to_owned()
                    });
                self.view.update(cx, |view, cx| {
                    if let Some(event) = event {
                        view.apply_reply(event, cx);
                    }
                    // The refused prompt stays in the composer.
                    if let Some(prompt) = prompt
                        && view.composer_text(cx).is_empty()
                    {
                        view.set_composer_text(&prompt, cx);
                    }
                });
                self.block_agent(Some(block), cx);
            }
        }
        self.remember_agent(cx);
    }

    /// Stop in the Claude Agent chat: its turn under way is cancelled, or
    /// if its session is still opening, its prompt is never sent; no other
    /// send goes until the turn has ended.
    fn stop_agent_turn(&mut self, cx: &mut Context<Self>) {
        let Some(agent) = &mut self.agent else {
            return;
        };
        let Some(turn) = agent.turn.as_mut().filter(|turn| !turn.stopped) else {
            return;
        };
        turn.stopped = true;
        agent.transcript.stop();
        let (chat, host) = (agent.id, agent.host.clone());
        host.update(cx, |host, cx| host.cancel(chat, cx));
        self.show_block(cx);
    }

    /// What the host tells the shown Claude Agent chat.
    fn host_event(&mut self, event: &AcpHostEvent, cx: &mut Context<Self>) {
        let Some(agent) = &mut self.agent else {
            return;
        };
        // The turn under way's, else the last's.
        let last = (self.view.read(cx).conversation().turns.len()).saturating_sub(1);
        let turn = agent.turn.map_or(last, |turn| turn.index);
        match event {
            AcpHostEvent::Update { chat, event } if *chat == agent.id => {
                if let Some((saved, replay)) = &mut agent.resuming {
                    // The history waits for the load's end; the title, the
                    // options and the mode apply now.
                    let shown = replay.apply((**event).clone(), &saved.worktree);
                    for shown in shown {
                        if matches!(shown, Shown::Title(_) | Shown::Options(_) | Shown::Mode(_)) {
                            self.show_update(turn, shown, cx);
                        }
                    }
                    return;
                }
                let worktree = agent.worktree.clone().unwrap_or_default();
                let shown = agent.transcript.apply((**event).clone(), &worktree);
                for shown in shown {
                    self.show_update(turn, shown, cx);
                }
            }
            AcpHostEvent::Ask { chat, tool, prompt } if *chat == agent.id => {
                let (tool, prompt) = (tool.clone(), prompt.clone());
                self.view
                    .update(cx, |view, cx| view.ask_permission(turn, tool, prompt, cx));
            }
            AcpHostEvent::AskClosed { chat, tool } if *chat == agent.id => {
                let tool = tool.clone();
                self.view
                    .update(cx, |view, cx| view.withdraw_permission(turn, &tool, cx));
            }
            AcpHostEvent::State { chat, state } if *chat == agent.id => {
                let block = match state {
                    Some(state) => AgentBlock::State(state.clone()),
                    None => AgentBlock::Untrusted,
                };
                self.block_agent(Some(block), cx);
            }
            AcpHostEvent::Config {
                chat,
                options,
                modes,
            } if *chat == agent.id => {
                agent.options = options.clone();
                agent.modes = modes.clone();
                cx.notify();
            }
            _ => {}
        }
    }

    /// Shows what an update changed, in turn `turn` or the header.
    fn show_update(&mut self, turn: usize, shown: Shown, cx: &mut Context<Self>) {
        match shown {
            Shown::Reply(event) => self.view.update(cx, |view, cx| view.apply_reply(event, cx)),
            Shown::Row(row) => self
                .view
                .update(cx, |view, cx| view.set_tool_row(turn, row, cx)),
            Shown::Plan(plan) => self
                .view
                .update(cx, |view, cx| view.set_plan(turn, plan, cx)),
            Shown::Title(title) => {
                if let Some(agent) = &mut self.agent {
                    agent.title = Some(title);
                }
            }
            Shown::Options(options) => {
                if let Some(agent) = &mut self.agent {
                    agent.options = options;
                }
            }
            Shown::Mode(mode) => {
                if let Some(modes) = self.agent.as_mut().and_then(|agent| agent.modes.as_mut()) {
                    modes.current_mode_id = mode;
                }
            }
        }
        cx.notify();
    }

    /// A Claude Agent picker row: sent to the adapter, applying from the
    /// next prompt; the header follows its answer.
    fn agent_pick(&mut self, pick: AgentPick, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = false;
        let focus = self.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
        let Some(agent) = &mut self.agent else {
            return;
        };
        // Options and the mode are set apart. An answer lands if the chat
        // shown is still this one and no later pick of its kind landed: a
        // later pick that fails leaves the earlier one's answer to land.
        let (option, seq) = match pick {
            AgentPick::Option { .. } => {
                agent.option_picks += 1;
                (true, agent.option_picks)
            }
            AgentPick::Mode(_) => {
                agent.mode_picks += 1;
                (false, agent.mode_picks)
            }
        };
        let (chat, host, epoch) = (agent.id, agent.host.clone(), agent.epoch);
        let latest = move |panel: &mut ChatPanel| {
            let Some(agent) = panel.agent.as_mut().filter(|agent| agent.epoch == epoch) else {
                return false;
            };
            let shown = if option {
                &mut agent.option_shown
            } else {
                &mut agent.mode_shown
            };
            let newer = seq > *shown;
            if newer {
                *shown = seq;
            }
            newer
        };
        let task = match pick {
            AgentPick::Option { config, value } => {
                let set = host.update(cx, |host, cx| {
                    host.set_config_option(chat, config, value, cx)
                });
                cx.spawn(async move |panel, cx| {
                    let options = set.await;
                    panel
                        .update(cx, |panel, cx| match options {
                            Ok(options) if latest(panel) => {
                                panel.show_update(0, Shown::Options(options), cx)
                            }
                            Ok(_) => {}
                            Err(error) => {
                                log::warn!("Claude Agent: the pick wasn't taken: {error:?}")
                            }
                        })
                        .ok();
                })
            }
            AgentPick::Mode(mode) => {
                let set = host.update(cx, |host, cx| host.set_mode(chat, mode.clone(), cx));
                cx.spawn(async move |panel, cx| {
                    let set = set.await;
                    panel
                        .update(cx, |panel, cx| match set {
                            Ok(()) if latest(panel) => panel.show_update(0, Shown::Mode(mode), cx),
                            Ok(()) => {}
                            Err(error) => {
                                log::warn!("Claude Agent: the mode wasn't set: {error:?}")
                            }
                        })
                        .ok();
                })
            }
        };
        task.detach();
    }

    /// The shown Claude Agent chat as a record, once its session opened.
    fn agent_record(&self, cx: &App) -> Option<AcpChat> {
        let agent = self.agent.as_ref()?;
        if agent.transcript.is_empty() {
            return None;
        }
        let (session, lane, worktree) = (
            agent.session.as_ref()?,
            agent.lane?,
            agent.worktree.clone()?,
        );
        let title = (agent.title.clone())
            .unwrap_or_else(|| self.view.read(cx).conversation().title.clone());
        Some(AcpChat {
            id: agent.id,
            agent: CLAUDE_AGENT.to_owned(),
            session: session.0.to_string(),
            lane: lane.get(),
            worktree,
            title,
            transcript: agent.transcript.to_saved(),
        })
    }

    /// Saves the shown Claude Agent chat under its folder, if it changed
    /// since the store last held it. Its folder is trusted: Claude Agent
    /// runs nowhere else, so there is nothing to keep in memory.
    fn remember_agent(&mut self, cx: &mut Context<Self>) {
        let Some(token) = self.home_token(cx) else {
            return;
        };
        self.save_agent(token, cx);
    }

    /// Saves the shown Claude Agent chat under `token`, as [`save_chat`]
    /// saves an API chat.
    ///
    /// [`save_chat`]: ChatPanel::save_chat
    fn save_agent(&mut self, token: chat_store_worker::Token, cx: &mut Context<Self>) {
        let worker = Worker::of(cx);
        let Some(record) = self.agent_record(cx) else {
            worker.release_token(token);
            return;
        };
        if self.acked_agent.get(&record.id) == Some(&record) {
            worker.release_token(token);
            return;
        }
        let base = (self.bases.entry(record.id))
            .or_insert_with(|| SaveState::new(0))
            .clone();
        let saved = worker.save(token, ChatRecord::Acp(record.clone()), base);
        cx.spawn(async move |panel, cx| {
            let result = saved.await;
            panel
                .update(cx, |panel, cx| match result {
                    Ok(Saved::Written { .. }) => {
                        panel.acked_agent.insert(record.id, record);
                    }
                    Ok(Saved::Copied { .. }) => {
                        panel.acked_agent.insert(record.id, record);
                        toast::show(
                            cx,
                            Toast::warning(tr!("workbench-chat-changed-elsewhere").to_string()),
                        );
                    }
                    Err(error) => panel.save_failed(record.id, error, cx),
                })
                .ok();
        })
        .detach();
    }

    /// Leaves the shown Claude Agent chat: saved as it is, its session
    /// closed and its lane ended (a turn running is stopped first).
    fn close_agent(&mut self, cx: &mut Context<Self>) {
        if self.agent.is_none() {
            return;
        }
        if let Some(agent) = self
            .agent
            .as_mut()
            .filter(|agent| agent.transcript.running())
        {
            agent.transcript.stop();
        }
        self.remember_agent(cx);
        self.discard_agent(cx);
    }

    /// Leaves the shown Claude Agent chat unsaved, as deleting it does: its
    /// session closed and its lane ended. Its turn's end, if one runs,
    /// lands nowhere.
    fn discard_agent(&mut self, cx: &mut Context<Self>) {
        if let Some(agent) = self.agent.take() {
            let chat = agent.id;
            agent.host.update(cx, |host, cx| host.close_chat(chat, cx));
        }
    }

    /// Remembers the Claude Agent notice was dismissed.
    fn dismiss_agent_notice(&mut self, cx: &mut Context<Self>) {
        self.agent_notice = false;
        cx.notify();
        let Some(file) = agent_notice_file(cx) else {
            return;
        };
        cx.background_spawn(async move {
            if let Err(error) = write_notice_seen(&file) {
                log::warn!("chat: couldn't write {}: {error}", file.display());
            }
        })
        .detach();
    }

    /// The picker button's label: the API chat's model and effort, or the
    /// Claude Agent chat's as its adapter names them.
    fn header_label(&self, cx: &App) -> Text {
        match &self.agent {
            Some(agent) => agent_picker_label(&agent.options),
            None => picker_label(self.view.read(cx).conversation()),
        }
    }

    /// The header's Agent choice: the shown chat's agent, which a press
    /// switches while the chat is empty.
    fn render_agent_choice(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = match self.shown_kind() {
            ChatKind::Api => text!("workbench-chat-agent-api"),
            ChatKind::Acp => text!("workbench-chat-agent-claude"),
        };
        let name = tr!(
            "workbench-chat-agent-name",
            current = label.resolve().to_string()
        );
        let empty = self.view.read(cx).conversation().turns.is_empty();
        let switchable = empty && (self.agent.is_some() || self.agent_available(cx));
        let toggle = cx.listener(|this, _, window, cx| this.toggle_agent(window, cx));
        Button::new(verbatim!("chat-agent-choice"), label)
            .small()
            .flex_shrink(1.)
            .min_w_0()
            .name(name.to_string())
            .debug_selector(|| verbatim!("chat-agent-choice").into())
            .disabled(!switchable)
            .on_click(toggle)
    }

    /// The Claude Agent notice (record § 9), over a Claude Agent chat until
    /// dismissed.
    fn render_agent_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.agent_notice || self.agent.is_none() {
            return None;
        }
        let ui = ui_theme(cx);
        let dismiss = cx.listener(|this, _, _, cx| this.dismiss_agent_notice(cx));
        let lines = [
            tr!("workbench-chat-agent-notice-sent"),
            tr!("workbench-chat-agent-notice-settings"),
            tr!("workbench-chat-agent-notice-mcp"),
            tr!("workbench-chat-agent-notice-sandbox"),
            tr!("workbench-chat-agent-notice-worktree"),
            tr!("workbench-chat-agent-notice-commands"),
        ];
        Some(
            v_flex()
                .debug_selector(|| verbatim!("chat-agent-notice").into())
                .gap_2()
                .p_3()
                .border_b_1()
                .border_color(ui.border)
                .text_color(ui.text)
                .children(lines.into_iter().map(|line| div().child(line.to_string())))
                .child(
                    h_flex().justify_end().child(
                        Button::new(
                            verbatim!("chat-agent-notice-dismiss"),
                            text!("workbench-chat-agent-notice-dismiss"),
                        )
                        .small()
                        .debug_selector(|| verbatim!("chat-agent-notice-dismiss").into())
                        .on_click(dismiss),
                    ),
                ),
        )
    }

    /// The picker's rows for the shown Claude Agent chat: the adapter's
    /// models, efforts and modes, the chat's own marked; a note before its
    /// session gave any.
    fn render_agent_picker(&self, agent: &AgentChat, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = ui_theme(cx);
        let rows = agent_picker_rows(&agent.options, agent.modes.as_ref());
        let list = v_flex()
            .id(verbatim!("chat-picker-list"))
            .debug_selector(|| verbatim!("chat-picker-list").into())
            .size_full()
            .gap_1()
            .p_2()
            .overflow_y_scroll();
        if rows.is_empty() {
            return list.child(
                div()
                    .text_color(ui.muted_text)
                    .child(tr!("workbench-chat-agent-picker-empty").to_string()),
            );
        }
        let mut section = None;
        let mut children: Vec<gpui::AnyElement> = Vec::new();
        for (i, (kind, label, current, pick)) in rows.into_iter().enumerate() {
            if section != Some(kind) {
                section = Some(kind);
                let heading = match kind {
                    AgentPickKind::Model => text!("workbench-chat-picker-model"),
                    AgentPickKind::Effort => text!("workbench-chat-picker-effort"),
                    AgentPickKind::Mode => text!("workbench-chat-picker-mode"),
                };
                children.push(
                    div()
                        .px_1()
                        .pt_1()
                        .text_color(ui.muted_text)
                        .child(heading.resolve())
                        .into_any_element(),
                );
            }
            let choose = cx.listener(move |this, _, window, cx| {
                this.agent_pick(pick.clone(), window, cx);
            });
            let button = Button::new(
                (verbatim!("chat-agent-row"), i),
                Text::verbatim(label.clone()),
            )
            .small()
            .ghost()
            .debug_selector(move || format!("{}-{i}", verbatim!("chat-agent-row")))
            .on_click(choose);
            let button = if current {
                button
                    .icon(fe_ui::Icon::Check)
                    .name(tr!("workbench-chat-picker-current", name = label).to_string())
            } else {
                button
            };
            children.push(button.into_any_element());
        }
        list.children(children)
    }

    /// Opens a link from a Claude Agent chat: a path in its lane's
    /// worktree, which mirrors the root, before its session opened in the
    /// root.
    fn open_agent_link(
        &mut self,
        path: &str,
        row: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let worktree = self.agent.as_ref().and_then(|agent| agent.worktree.clone());
        let (Some(worktree), Some(workbench)) = (worktree, self.workbench()) else {
            return self.open_link(path, row, window, cx);
        };
        let rel = path.to_owned();
        let located = cx.background_spawn(async move { chat_apply::locate(&worktree, &rel, &[]) });
        let reveal = row.map(|row| crate::pane::Reveal {
            row: row.saturating_sub(1),
            columns: 0..0,
            within_row: false,
        });
        let (rel, chat) = (path.to_owned(), self.agent.as_ref().map(|agent| agent.id));
        cx.spawn_in(window, async move |panel, cx| {
            let located = match located.await {
                Ok(located) => located,
                Err(why) => return log::info!("chat: not opening a link to {rel}: {why}"),
            };
            (panel.update_in(cx, |panel, window, cx| {
                // Not for another chat.
                if panel.agent.as_ref().map(|agent| agent.id) != chat {
                    return;
                }
                let pane = workbench.read(cx).pane().clone();
                pane.update(cx, |pane, cx| {
                    pane.open_at(located.path, reveal, window, cx)
                });
            }))
            .ok();
        })
        .detach();
    }
}

/// The active editor's file as it is: under which root and root
/// generation, in which editor, at which path, at which version of its
/// text, read or saved when.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveFile {
    root: Option<PathBuf>,
    generation: u64,
    editor: EntityId,
    path: PathBuf,
    buffer: fe_buffer::BufferId,
    version: fe_buffer::Version,
    disk: Option<fe_buffer::DiskStamp>,
}

impl ActiveFile {
    /// The active editor's, if it has a file.
    fn of(workbench: &Workbench, generation: u64, cx: &App) -> Option<ActiveFile> {
        let editor = workbench.active_editor(cx)?;
        let model = editor.read(cx).model();
        let buffer = model.buffer();
        Some(ActiveFile {
            root: workbench.root().map(Path::to_owned),
            generation,
            editor: editor.entity_id(),
            path: model.path()?.to_owned(),
            buffer: buffer.id(),
            version: buffer.version(),
            disk: buffer.disk_stamp(),
        })
    }
}

/// Runs command `id`, if a command of that ID exists yet.
fn run_command(id: &str, window: &mut Window, cx: &mut App) {
    let invocation = Invocation::of(id).expect("a valid command ID");
    if typed_command(&invocation.command, cx).is_none() {
        log::info!("chat: {id} isn't available yet");
        return;
    }
    if let Err(error) = dispatch_invocation(invocation, window, cx) {
        log::warn!("{error}");
    }
}

#[cfg(test)]
impl ChatPanel {
    pub(crate) fn view(&self) -> &Entity<ChatView> {
        &self.view
    }

    pub(crate) fn key_origin(&self) -> Option<KeyOrigin> {
        self.key.as_ref().map(|(origin, _)| *origin)
    }

    pub(crate) fn options(&self) -> ChatOptions {
        self.options
    }

    pub(crate) fn grants(&self) -> &Grants {
        &self.grants
    }

    pub(crate) fn set_grants(&mut self, grants: Grants, cx: &mut Context<Self>) {
        self.grants = grants.clone();
        (self.tool_loop).update(cx, |tool_loop, _| tool_loop.set_grants(grants));
        self.generation += 1;
        self.applies.stale();
        let (generation, read) = (self.generation, self.grants.allows(&Capability::BufferRead));
        self.view.update(cx, |view, cx| {
            if !read {
                view.clear_attachments(cx);
            }
            view.set_authorization(generation);
        });
        self.set_context(None, cx);
        self.gather(cx);
    }

    pub(crate) fn key_form_closed(&self) -> bool {
        self.key_form.is_none()
    }

    pub(crate) fn notice(&self) -> bool {
        self.notice
    }

    /// The titles History shows, if it does.
    pub(crate) fn history_titles(&self) -> Option<Vec<String>> {
        let rows = self.history.as_ref()?;
        Some(rows.iter().map(|row| row.title.clone()).collect())
    }

    pub(crate) fn header_note(&self) -> Option<SharedString> {
        self.key_note()
    }

    /// The model picker button's label now.
    pub(crate) fn picker_label(&self, cx: &App) -> String {
        self.header_label(cx).resolve().to_string()
    }

    /// Whether the model picker shows.
    pub(crate) fn picker_open(&self) -> bool {
        self.picker
    }

    /// Whether the shown chat is a Claude Agent chat.
    pub(crate) fn agent_shown(&self) -> bool {
        self.agent.is_some()
    }

    /// Whether the Claude Agent notice shows over a Claude Agent chat.
    pub(crate) fn agent_notice_shown(&self) -> bool {
        self.agent_notice && self.agent.is_some()
    }

    /// The shown Claude Agent chat's id.
    pub(crate) fn agent_chat(&self) -> Option<ChatId> {
        self.agent.as_ref().map(|agent| agent.id)
    }

    /// Whether the shown Claude Agent chat's opening, prompt, resume or
    /// Retry is under way.
    pub(crate) fn agent_busy(&self) -> bool {
        (self.agent.as_ref()).is_some_and(|agent| agent.task.is_some())
    }

    /// Deletes the shown chat, as its confirmed Delete does.
    pub(crate) fn delete_shown_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.view.read(cx).conversation().id;
        let origin = self.home.clone();
        self.delete_chat_now(id, origin, window, cx);
    }

    /// The Claude Agent picker's rows now: label, and whether current.
    pub(crate) fn agent_picker(&self) -> Vec<(String, bool)> {
        let Some(agent) = &self.agent else {
            return Vec::new();
        };
        (agent_picker_rows(&agent.options, agent.modes.as_ref()).into_iter())
            .map(|(_, label, current, _)| (label, current))
            .collect()
    }

    /// Opens chat `id` as History's row does.
    pub(crate) fn open_chat_from_history(
        &mut self,
        id: ChatId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_history_chat(id, window, cx);
    }
}

impl Render for ChatPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The first draw reads the key, past the frame.
        if !self.key_read {
            self.key_read = true;
            cx.defer_in(window, |this, _, cx| this.reload_key(cx));
        }
        if self.workbench.is_none()
            && let Some(Some(workbench)) = window.root::<Workbench>()
        {
            self.follow(&workbench, cx);
        }
        let ui = ui_theme(cx);
        let new_chat = cx.listener(|this, _, window, cx| {
            kiln::with_cx(window, cx, |cx| this.new_chat(cx));
        });
        // Under the buttons, on a line of its own, so the picker beside
        // them never squeezes it into a column.
        let note = self.key_note().map(|note| {
            div()
                .debug_selector(|| "chat-key-note".into())
                .px_2()
                .pb_1()
                .text_color(ui.muted_text)
                .child(note)
        });
        let history = cx.listener(|this, _, _, cx| this.toggle_history(cx));
        let picker = cx.listener(|this, _, _, cx| this.toggle_picker(cx));
        let picker_label = self.header_label(cx);
        let agent_choice = self.render_agent_choice(cx);
        let picker_name = tr!(
            "workbench-chat-picker-name",
            current = picker_label.resolve().to_string()
        )
        .to_string();
        let buttons = h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .items_center()
            .child(
                // It takes the room the others leave, and in a narrow
                // panel its label ends in an ellipsis, as the Agent
                // choice's does: the two give up room in proportion.
                h_flex().flex_grow(1.).flex_shrink(1.).min_w_0().child(
                    Button::new(verbatim!("chat-model-picker"), picker_label)
                        .small()
                        .flex_shrink(1.)
                        .min_w_0()
                        .name(picker_name)
                        .debug_selector(|| "chat-model-picker".into())
                        .on_click(picker),
                ),
            )
            .child(h_flex().flex_shrink(1.).min_w_0().child(agent_choice))
            .child(
                Button::new(verbatim!("chat-history"), text!("workbench-chat-history"))
                    .small()
                    .debug_selector(|| "chat-history".into())
                    .on_click(history),
            )
            .child(
                Button::new(verbatim!("chat-new"), text!("workbench-chat-new"))
                    .small()
                    .debug_selector(|| "chat-new".into())
                    .on_click(new_chat),
            );
        let header = v_flex()
            .border_b_1()
            .border_color(ui.border)
            .child(buttons)
            .children(note);
        let root = v_flex()
            .size_full()
            .child(header)
            .child(match &self.key_form {
                Some(form) => div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_key_form(form, window, cx)),
                None => match &self.history {
                    Some(rows) => div()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_history(rows, cx)),
                    None if self.picker => match &self.agent {
                        Some(agent) => div()
                            .flex_1()
                            .min_h_0()
                            .child(self.render_agent_picker(agent, cx)),
                        None => div().flex_1().min_h_0().child(self.render_picker(cx)),
                    },
                    None => v_flex()
                        .flex_1()
                        .min_h_0()
                        .children(self.render_agent_notice(cx))
                        .child(div().flex_1().min_h_0().child(self.view.clone())),
                },
            })
            .children(self.render_continue(cx));
        <Self as kiln::ViewCommands>::attach(root, cx)
    }
}

impl Focusable for ChatPanel {
    /// The key form's field while it shows, else the composer's.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.key_form {
            Some(form) => form.field.focus_handle(cx),
            None => self.view.focus_handle(cx),
        }
    }
}

impl Workbench {
    /// Shows the Chat panel.
    pub(crate) fn open_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_dock_op(DockOp::ShowChat, window, cx);
    }

    /// Shows the Chat panel with its key form.
    fn set_chat_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_chat(window, cx);
        if let Some(panel) = self.dock().read(cx).chat().cloned() {
            panel.update(cx, |panel, cx| panel.show_key_form(window, cx));
        }
    }

    /// Shows the Chat panel with the active editor's selection attached, or
    /// its current row if empty, and the composer focused.
    fn ask_about_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.active_editor(cx).and_then(|editor| {
            let model = editor.read(cx).model();
            selection_or_row(self.root(), model)
        });
        self.open_chat(window, cx);
        let Some(panel) = self.dock().read(cx).chat().cloned() else {
            return;
        };
        panel.update(cx, |panel, cx| {
            // The key form stands in for the chat while open.
            panel.close_key_form(window, cx);
            if let Some(item) = item {
                panel.view.update(cx, |view, cx| view.attach(item, cx));
            }
            let focus = panel.focus_handle(cx);
            window.focus(&focus, cx);
        });
    }

    /// Clears the chat's key.
    fn clear_chat_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_chat(window, cx);
        if let Some(panel) = self.dock().read(cx).chat().cloned() {
            panel.update(cx, |panel, cx| panel.clear_key(window, cx));
        }
    }
}

/// `model`'s primary selection as a chip's item, or its caret's row if the
/// selection is empty; `None` if that is empty or over [`MAX_FILE`].
fn selection_or_row(root: Option<&Path>, model: &EditorModel) -> Option<ContextItem> {
    let range = model.primary_selection().range;
    let text = model.text();
    let (start, end) = (
        text.offset_to_point(range.start),
        text.offset_to_point(range.end),
    );
    let (range, first, last) = if range.is_empty() {
        let at = text.row_start(start.row);
        (
            at..at + text.row_len(start.row) as usize,
            start.row,
            start.row,
        )
    } else {
        // A selection ending at a row's start doesn't take that row.
        let last = if end.column == 0 && end.row > start.row {
            end.row - 1
        } else {
            end.row
        };
        (range, start.row, last)
    };
    if range.is_empty() || range.len() > MAX_FILE {
        return None;
    }
    let path = chat_context::shown_path(root, model.path());
    let rows = Rows {
        first: first + 1,
        last: last + 1,
    };
    Some(ContextItem {
        label: format!("{path}:{rows}"),
        kind: ContextKind::Selection { path, rows },
        text: text.slice_to_string(range),
    })
}

/// Whether the app's decisions trust the folder at canonical `root`, its own
/// or an ancestor's; a window with no folder has no trust to ask.
fn folder_trusted(root: Option<&Path>, cx: &App) -> bool {
    root.is_none_or(|root| kiln_shell::trust::decided(root, cx) == Some(true))
}

/// Sets the trust of every folder the chat store tracks from the app's
/// decisions, shown in a window or not.
fn refresh_trust(cx: &mut App) {
    let worker = Worker::of(cx);
    let cx: &App = cx;
    worker.refresh(|target| folder_trusted(target.root.as_deref(), cx));
}

/// Has the worker track `workbench`'s folder.
fn track_workbench(workbench: &Workbench, cx: &mut App) {
    let Some(state) = state_dir(cx) else {
        return;
    };
    let root = workbench.root().map(canonical_root);
    let trusted = folder_trusted(root.as_deref(), cx);
    let target = Target {
        dir: folder_dir(&state, root.as_deref()),
        root,
    };
    Worker::of(cx).track(&target, trusted);
}

/// Whether the window's `workbench`'s chat has a key, as read so far
/// (see [`provider`], which reads it).
pub(crate) fn has_key(workbench: &Workbench, cx: &App) -> bool {
    (workbench.dock().read(cx).chat()).is_some_and(|panel| panel.read(cx).key.is_some())
}

/// The chat's provider and settings for the window's `workbench`, the same
/// Claude client and key the chat uses; `None` without a key. The key is
/// read first if the chat never drew, which an environment key answers at
/// once and the keychain's does a moment later.
pub(crate) fn provider(
    workbench: &Workbench,
    cx: &mut App,
) -> Option<(Arc<dyn ChatProvider>, ChatSettings)> {
    let panel = workbench.dock().read(cx).chat().cloned()?;
    panel.update(cx, |panel, cx| {
        if !panel.key_read {
            panel.reload_key(cx);
        }
    });
    let provider = panel.read(cx).current.clone()?;
    Some((provider, new_chat_settings(cx).0))
}

/// Runs `chat.open`, `chat.set_api_key` and `chat.clear_api_key` in the
/// window they were invoked in, wherever focus is: the workbench's root
/// doesn't attach the panel's commands. After the dispatch, which has the
/// window out. `chat.new` outside a chat panel, as in a remote window, which
/// has none, shows the remote notice there ([`Workbench::refuse_remote_ai`]).
pub(crate) fn init(cx: &mut App) {
    // The worker's view of each folder's trust follows the app's decisions,
    // not a window's: an unresolved window is no revocation, and a folder
    // no window shows is followed too.
    cx.observe_new(|workbench: &mut Workbench, _, cx| {
        let this = cx.entity();
        cx.subscribe(&this, |workbench, _, _: &RootChanged, cx| {
            track_workbench(workbench, cx);
        })
        .detach();
        kiln_shell::trust::observe(cx, |_, cx| refresh_trust(cx)).detach();
        track_workbench(workbench, cx);
    })
    .detach();
    cx.on_action(|_: &OpenChat, cx| {
        on_workbench(cx, Workbench::open_chat);
    });
    cx.on_action(|_: &AskAboutSelection, cx| {
        on_workbench(cx, Workbench::ask_about_selection);
    });
    // The panel runs `chat.new`; with none to, in a remote window, a key
    // for it shows the notice (D § 10), and in a local one does nothing.
    cx.on_action(|_: &NewChat, cx| {
        on_workbench(cx, |workbench, _, cx| {
            workbench.refuse_remote_ai(DockOp::ShowChat, cx);
        });
    });
    cx.on_action(|_: &SetApiKey, cx| {
        on_workbench(cx, Workbench::set_chat_key);
    });
    cx.on_action(|_: &ClearApiKey, cx| {
        on_workbench(cx, Workbench::clear_chat_key);
    });
}

/// Runs `run` on the workbench of the window a command was invoked in.
fn on_workbench(cx: &mut App, run: fn(&mut Workbench, &mut Window, &mut Context<Workbench>)) {
    let Some(handle) = dispatch_window(cx).or_else(|| cx.active_window()) else {
        return;
    };
    cx.defer(move |cx| {
        handle
            .update(cx, |_, window, cx| {
                let Some(Some(workbench)) = window.root::<Workbench>() else {
                    return;
                };
                workbench.update(cx, |workbench, cx| run(workbench, window, cx));
            })
            .ok();
    });
}

// The buttons that call it are the next cards.
#[allow(dead_code)]
#[path = "agent_actions.rs"]
pub(crate) mod agent_actions;

#[cfg(test)]
#[path = "chat_panel_tests.rs"]
mod chat_panel_tests;

#[cfg(test)]
#[path = "chat_picker_tests.rs"]
mod chat_picker_tests;
