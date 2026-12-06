//! The fake ACP agent for fe-acp's tests (decision record § 12).
//!
//! It is the crate's own `Agent.v1()` playing a JSON [`Script`], given as
//! its argument: inline when it starts with `{`, else the path of a file.
//! The script sets:
//!
//! - the adapter version `initialize` reports, and an `_auth/status_update`
//!   to send;
//! - an error for `session/new` or `session/load` (`authRequired`, a
//!   sandbox that can't run);
//! - the configuration options and modes `session/new` and `session/load`
//!   answer with, which `session/set_config_option` and `session/set_mode`
//!   change, and the updates `session/load` replays;
//! - one [`Turn`] per prompt: updates to send, a permission request and the
//!   option it expects back, a `SandboxNetworkAccess` request, a Bash call
//!   (run as Claude Code runs it, in the session's `cwd`), waiting for a
//!   cancel, an error, a stop reason, or exiting mid-turn;
//! - lines to write to stderr, a child to start in its process group, and
//!   whether it lingers after its stdin closes.
//!
//! It records what it received as JSON lines in the script's `record` file:
//! `{"method", "params"}` for each request and notification,
//! `"answer:<tool call>"` for each answer to a permission request,
//! `"bash"` for each Bash call run (in the background or not, and where),
//! and `"started"` (its environment and arguments) and `"child"` (the
//! child's pid) for the process tests.
//!
//! In-process tests run [`serve`] over `Channel::duplex()` (they include
//! this file as a module); process tests run the binary through
//! `CARGO_BIN_EXE_fe-acp-fake-agent`, or, in another crate that includes
//! this file, their own test binary calling [`run`].

use std::fs::{File, OpenOptions};
use std::io::{BufRead as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::{Agent, Client, ConnectTo, Error, Lines, UntypedMessage};
use fe_acp::schema::{
    AgentCapabilities, CancelNotification, CloseSessionRequest, CloseSessionResponse, ContentBlock,
    ContentChunk, Implementation, InitializeRequest, InitializeResponse, LoadSessionRequest,
    LoadSessionResponse, NewSessionRequest, NewSessionResponse, PermissionOption,
    PermissionOptionKind, PromptRequest, PromptResponse, RequestPermissionRequest,
    ResumeSessionRequest, ResumeSessionResponse, SessionConfigKind, SessionConfigOption,
    SessionModeState, SessionNotification, SessionUpdate, SetSessionConfigOptionRequest,
    SetSessionConfigOptionResponse, SetSessionModeRequest, SetSessionModeResponse, StopReason,
    ToolCall, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use futures::channel::{mpsc, oneshot};
use futures::{SinkExt as _, StreamExt as _};
use serde::Deserialize;
use serde_json::{Value, json};

/// The session id the fake gives its first new session; later ones are
/// `fake-session-2`, `fake-session-3` and so on.
pub(crate) const SESSION: &str = "fake-session";

/// The id of the `n`th session opened, from 1.
pub(crate) fn session_id(n: usize) -> String {
    if n <= 1 {
        SESSION.to_owned()
    } else {
        format!("{SESSION}-{n}")
    }
}

/// What the fake plays.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Script {
    /// Where it records what it received, as JSON lines.
    pub(crate) record: Option<PathBuf>,
    /// `agentInfo.version` (by default `0.106.0`); `null` sends no
    /// `agentInfo`.
    pub(crate) version: Option<String>,
    /// Sends `_auth/status_update` with this kind (and an email, which the
    /// client must not keep) before answering `session/new`.
    pub(crate) auth_status: Option<String>,
    /// `session/new` fails with this.
    pub(crate) new_error: Option<ScriptError>,
    /// `session/load` fails with this.
    pub(crate) load_error: Option<ScriptError>,
    /// The first this many `session/load`s fail, as an internal error.
    pub(crate) failed_loads: usize,
    /// `session/load` waits until this file exists before it answers.
    pub(crate) load_gate: Option<PathBuf>,
    /// `initialize` waits until this file exists before it answers.
    pub(crate) initialize_gate: Option<PathBuf>,
    /// `session/new` waits until this file exists before it answers.
    pub(crate) new_gate: Option<PathBuf>,
    /// `session/set_config_option` answers once this file exists.
    pub(crate) config_gate: Option<PathBuf>,
    /// `session/set_mode` answers once this file exists.
    pub(crate) mode_gate: Option<PathBuf>,
    /// `session/close` answers once this file exists.
    pub(crate) close_gate: Option<PathBuf>,
    /// Values `session/set_config_option` and `session/set_mode` refuse,
    /// at once, with an internal error.
    pub(crate) refused_values: Vec<String>,
    /// The configuration options (ACP `SessionConfigOption` JSON)
    /// `session/new` and `session/load` answer with. A
    /// `session/set_config_option` sets a select's current value, and is
    /// answered with them all.
    pub(crate) config_options: Vec<Value>,
    /// The modes (ACP `SessionModeState` JSON) `session/new` and
    /// `session/load` answer with. A `session/set_mode` sets the current
    /// one.
    pub(crate) modes: Option<Value>,
    /// The updates (ACP `SessionUpdate` JSON) `session/load` replays before
    /// it answers; by default a one-line user message, `earlier`.
    pub(crate) replay: Option<Vec<Value>>,
    /// `(byte, count)`: written to stderr at start, first, with no newline.
    pub(crate) stderr_fill: Option<(u8, usize)>,
    /// Raw bytes written to stderr at start, after the fill.
    pub(crate) stderr_bytes: Vec<u8>,
    /// Lines written to stderr at start, last.
    pub(crate) stderr: Vec<String>,
    /// Starts `sleep 300` in its process group, and records its pid.
    pub(crate) spawn_child: bool,
    /// Keeps running after its stdin closes, until killed.
    pub(crate) linger: bool,
    /// One per prompt, in order; prompts past the end end their turn at
    /// once.
    pub(crate) turns: Vec<Turn>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            record: None,
            version: Some("0.106.0".into()),
            auth_status: None,
            new_error: None,
            load_error: None,
            failed_loads: 0,
            load_gate: None,
            initialize_gate: None,
            new_gate: None,
            config_gate: None,
            mode_gate: None,
            close_gate: None,
            refused_values: Vec::new(),
            config_options: Vec::new(),
            modes: None,
            replay: None,
            stderr_fill: None,
            stderr_bytes: Vec::new(),
            stderr: Vec::new(),
            spawn_child: false,
            linger: false,
            turns: Vec::new(),
        }
    }
}

/// A JSON-RPC error the script answers with.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScriptError {
    /// Its code: `-32000` is `authRequired`.
    pub(crate) code: i32,
    /// Its message.
    pub(crate) message: String,
}

/// One turn: what a prompt does, in this order.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Turn {
    /// Sends `_auth/status_update` with this kind first: Claude Code logged
    /// in or out mid-session.
    pub(crate) auth_status: Option<String>,
    /// Agent message chunks to send.
    pub(crate) updates: Vec<String>,
    /// Updates of any kind (ACP `SessionUpdate` JSON) to send after them.
    pub(crate) session_updates: Vec<Value>,
    /// Asks permission for Claude Code's live sandbox network request to
    /// this host (tool `SandboxNetworkAccess`, kind `Other`), as tool call
    /// `network`, and records the answer.
    pub(crate) network: Option<String>,
    /// Asks permission for Claude Code's Edit of this path (relative to
    /// the session's `cwd`, or absolute), as tool call `edit`, and records
    /// the answer. Nothing is written.
    pub(crate) edit: Option<String>,
    /// A Bash call, tool call `bash`: asks permission for it and, allowed,
    /// runs it.
    pub(crate) bash: Option<Bash>,
    /// Exits the process with this code, after the updates, the network
    /// request, the edit and the Bash call, and a line on stderr.
    pub(crate) exit: Option<i32>,
    /// Fails the prompt with this.
    pub(crate) error: Option<ScriptError>,
    /// Closes the process's stdout (after the updates and a line on
    /// stderr) and never answers: the transport fails while the process
    /// stays alive.
    pub(crate) hang_up: bool,
    /// Asks permission for this tool call, and records the answer.
    pub(crate) permission: Option<String>,
    /// The option the permission request expects back; another answer is
    /// recorded as `"unexpected:<tool call>"`.
    pub(crate) expect: Option<String>,
    /// Before anything else, waits for the previous turn's response.
    pub(crate) after_previous: bool,
    /// Waits for `session/cancel`, then ends with the `cancelled` stop
    /// reason. The permission request, if any, stays unanswered meanwhile.
    pub(crate) wait_for_cancel: bool,
    /// After the cancel, waits for the next prompt to arrive, then asks
    /// permission for this tool call before the turn ends.
    pub(crate) late_permission: Option<String>,
    /// The permission request offers no reject option: allow, and always
    /// allow, only.
    pub(crate) no_reject: bool,
    /// With `wait_for_cancel`, the cancelled turn's response waits until
    /// this file exists.
    pub(crate) cancel_gate: Option<PathBuf>,
    /// With `wait_for_cancel`, updates (ACP `SessionUpdate` JSON) sent once
    /// the cancel came, before the response.
    pub(crate) after_cancel: Vec<Value>,
    /// The stop reason: `end_turn` (the default), `max_tokens`,
    /// `refusal`, `cancelled`.
    pub(crate) stop: Option<String>,
}

/// A Bash call, as Claude Code's Bash tool takes it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Bash {
    /// The command, run with `sh -c` in the session's `cwd`.
    pub(crate) command: String,
    /// Asks to run it in the background. As Claude Code does, it runs in
    /// the background only when `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS` isn't
    /// `1`: then the turn ends without waiting for it. Otherwise it runs in
    /// the foreground, and the turn ends after it.
    pub(crate) run_in_background: bool,
}

/// Waits until `gate`, if there is one, exists.
async fn wait_for(gate: Option<&Path>) {
    if let Some(gate) = gate {
        while !gate.exists() {
            async_io::Timer::after(std::time::Duration::from_millis(10)).await;
        }
    }
}

/// Appends what the fake received to the record file.
#[derive(Clone)]
pub(crate) struct Recorder(Option<Arc<Mutex<File>>>);

impl Recorder {
    fn open(path: Option<&PathBuf>) -> Self {
        Self(path.map(|path| {
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap_or_else(|err| panic!("opening {}: {err}", path.display()));
            Arc::new(Mutex::new(file))
        }))
    }

    pub(crate) fn push(&self, method: &str, params: Value) {
        let Some(file) = &self.0 else {
            return;
        };
        let line = json!({ "method": method, "params": params });
        let mut file = file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }

    fn record<T: serde::Serialize>(&self, method: &str, params: &T) {
        self.push(method, serde_json::to_value(params).unwrap_or(Value::Null));
    }
}

/// Counts events (cancels, prompts arrived, turns answered), and wakes
/// turns waiting for a count.
#[derive(Default)]
struct Counter {
    count: AtomicUsize,
    waiting: Mutex<Vec<(usize, oneshot::Sender<()>)>>,
}

impl Counter {
    fn get(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    /// Counts one, and returns the count before it.
    fn bump(&self) -> usize {
        let mut waiting = self.waiting.lock().unwrap();
        let before = self.count.fetch_add(1, Ordering::SeqCst);
        let now = before + 1;
        let (ready, left) = std::mem::take(&mut *waiting)
            .into_iter()
            .partition(|(at_least, _)| *at_least <= now);
        *waiting = left;
        for (_, waiter) in ready {
            let _ = waiter.send(());
        }
        before
    }

    /// Waits until the count is at least `n`.
    async fn at_least(&self, n: usize) {
        let (tx, rx) = oneshot::channel();
        {
            let mut waiting = self.waiting.lock().unwrap();
            if self.get() >= n {
                return;
            }
            waiting.push((n, tx));
        }
        let _ = rx.await;
    }
}

#[derive(Default)]
struct Counters {
    cancels: Counter,
    prompts: Counter,
    answered: Counter,
    loads: Counter,
}

fn script_error(error: &ScriptError) -> Error {
    Error::new(error.code, error.message.clone())
}

/// Allow, always allow, and reject unless `reject` is false.
fn permission_options(reject: bool) -> Vec<PermissionOption> {
    let mut options = vec![
        PermissionOption::new("allow-once", "Allow", PermissionOptionKind::AllowOnce),
        PermissionOption::new(
            "allow-with-updates",
            "Always allow",
            PermissionOptionKind::AllowAlways,
        ),
    ];
    if reject {
        options.push(PermissionOption::new(
            "reject-once",
            "Reject",
            PermissionOptionKind::RejectOnce,
        ));
    }
    options
}

/// Asks permission for `tool`, with a reject option if `reject`, and
/// records the answer.
async fn ask(
    cx: &ConnectionTo<Client>,
    recorder: &Recorder,
    session: &str,
    tool: &str,
    expect: Option<&str>,
    reject: bool,
) {
    let call = ToolCallUpdate::new(
        tool.to_owned(),
        ToolCallUpdateFields::new()
            .title(format!("Run {tool}"))
            .kind(ToolKind::Execute)
            .raw_input(json!({ "command": tool })),
    );
    ask_call(
        cx,
        recorder,
        session,
        call,
        expect,
        permission_options(reject),
    )
    .await;
}

/// Asks permission for `call`, offering `options`, and records the answer
/// under its id. Returns the option selected, if one was.
async fn ask_call(
    cx: &ConnectionTo<Client>,
    recorder: &Recorder,
    session: &str,
    call: ToolCallUpdate,
    expect: Option<&str>,
    options: Vec<PermissionOption>,
) -> Option<String> {
    let tool = call.tool_call_id.0.to_string();
    let request = RequestPermissionRequest::new(session.to_owned(), call, options);
    match cx.send_request(request).block_task().await {
        Ok(response) => {
            let outcome = serde_json::to_value(&response.outcome).unwrap_or(Value::Null);
            let selected = outcome
                .get("optionId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(expect) = expect
                && selected.as_deref() != Some(expect)
            {
                recorder.push(&format!("unexpected:{tool}"), outcome.clone());
            }
            recorder.push(&format!("answer:{tool}"), outcome);
            selected
        }
        Err(err) => {
            recorder.push(
                &format!("answer:{tool}"),
                json!({ "error": err.code.value() }),
            );
            None
        }
    }
}

/// Claude Code's live sandbox network request for `host`.
/// Sends `_auth/status_update` with `kind`, and the account details the
/// client must never keep.
fn send_auth_status(
    cx: &ConnectionTo<Client>,
    kind: &str,
) -> Result<(), agent_client_protocol::Error> {
    cx.send_notification(UntypedMessage::new(
        "_auth/status_update",
        json!({
            "kind": kind,
            "email": "someone@example.com",
            "organization": "Example",
        }),
    )?)
}

async fn ask_network(cx: &ConnectionTo<Client>, recorder: &Recorder, session: &str, host: &str) {
    let call = ToolCallUpdate::new(
        "network",
        ToolCallUpdateFields::new()
            .title("SandboxNetworkAccess")
            .kind(ToolKind::Other)
            .raw_input(json!({ "host": host })),
    );
    ask_call(cx, recorder, session, call, None, permission_options(true)).await;
}

/// Plays a Bash call, tool call `bash`: its row, the permission request,
/// and, allowed once, the command run in `cwd` (see [`Bash`]), then its row
/// completed.
async fn run_bash(
    cx: &ConnectionTo<Client>,
    recorder: &Recorder,
    session: &str,
    bash: &Bash,
    cwd: Option<&Path>,
) -> Result<(), Error> {
    let input = json!({
        "command": bash.command,
        "run_in_background": bash.run_in_background,
    });
    cx.send_notification(SessionNotification::new(
        session.to_owned(),
        SessionUpdate::ToolCall(
            ToolCall::new("bash", "Bash")
                .kind(ToolKind::Execute)
                .raw_input(input.clone()),
        ),
    ))?;
    let call = ToolCallUpdate::new(
        "bash",
        ToolCallUpdateFields::new()
            .title("Bash")
            .kind(ToolKind::Execute)
            .raw_input(input),
    );
    let selected = ask_call(cx, recorder, session, call, None, permission_options(true)).await;
    let status = if selected.as_deref() == Some("allow-once") {
        let disabled = std::env::var("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS").as_deref() == Ok("1");
        let background = bash.run_in_background && !disabled;
        let mut command = std::process::Command::new("sh");
        command
            .args(["-c", &bash.command])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        recorder.push("bash", json!({ "background": background, "cwd": cwd }));
        let mut child = command.spawn().expect("starting sh");
        if background {
            // Never waited for, as a background task outlives its turn.
            std::mem::forget(child);
        } else {
            // Waited for on a thread, so the connection goes on meanwhile.
            let (done, waited) = oneshot::channel();
            std::thread::spawn(move || {
                let _ = done.send(child.wait());
            });
            let _ = waited.await;
        }
        ToolCallStatus::Completed
    } else {
        ToolCallStatus::Failed
    };
    cx.send_notification(SessionNotification::new(
        session.to_owned(),
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            "bash",
            ToolCallUpdateFields::new().status(status),
        )),
    ))?;
    Ok(())
}

fn stop_reason(stop: Option<&str>) -> StopReason {
    match stop {
        Some("max_tokens") => StopReason::MaxTokens,
        Some("refusal") => StopReason::Refusal,
        Some("cancelled") => StopReason::Cancelled,
        _ => StopReason::EndTurn,
    }
}

/// Closes stdout, so the client's side of the transport ends.
#[cfg(unix)]
fn hang_up() {
    use std::os::fd::FromRawFd as _;
    // SAFETY: fd 1 is this process's stdout, open since it started. Owning
    // and dropping it closes it; the writer thread's later writes fail,
    // which ends that thread.
    drop(unsafe { std::os::fd::OwnedFd::from_raw_fd(1) });
}

/// Closes stdout, so the client's side of the transport ends.
#[cfg(windows)]
fn hang_up() {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    // SAFETY: this is the process's stdout handle, open since it started.
    // Owning and dropping it closes it. Nothing writes to stdout after: the
    // turn that hangs up never answers, and the client's side has ended.
    drop(unsafe { OwnedHandle::from_raw_handle(std::io::stdout().as_raw_handle()) });
}

#[cfg(not(any(unix, windows)))]
fn hang_up() {
    std::process::exit(9);
}

/// Plays `script` on `transport` until the client's side closes.
pub(crate) async fn serve(
    transport: impl ConnectTo<Agent> + 'static,
    script: Script,
) -> Result<(), Error> {
    let recorder = Recorder::open(script.record.as_ref());
    let script = Arc::new(script);
    let counters = Arc::new(Counters::default());
    let sessions = Arc::new(Mutex::new(Sessions::new(&script)));

    Agent
        .v1()
        .name("fe-acp-fake-agent")
        .on_receive_request(
            {
                let recorder = recorder.clone();
                let script = script.clone();
                async move |request: InitializeRequest, responder, cx| {
                    recorder.record("initialize", &request);
                    let mut response = InitializeResponse::new(request.protocol_version)
                        .agent_capabilities(AgentCapabilities::new().load_session(true));
                    if let Some(version) = &script.version {
                        response = response
                            .agent_info(Implementation::new("claude-agent-acp", version.clone()));
                    }
                    let gate = script.initialize_gate.clone();
                    cx.spawn(async move {
                        wait_for(gate.as_deref()).await;
                        responder.respond(response)
                    })
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let recorder = recorder.clone();
                let script = script.clone();
                let sessions = sessions.clone();
                async move |request: NewSessionRequest, responder, cx| {
                    recorder.record("session/new", &request);
                    if let Some(kind) = &script.auth_status {
                        send_auth_status(&cx, kind)?;
                    }
                    if let Some(error) = &script.new_error {
                        return responder.respond_with_error(script_error(error));
                    }
                    let response = {
                        let mut sessions = sessions.lock().unwrap();
                        sessions.opened += 1;
                        let id = session_id(sessions.opened);
                        sessions.cwd.insert(id.clone(), request.cwd.clone());
                        NewSessionResponse::new(id)
                            .config_options(sessions.config_options())
                            .modes(sessions.modes.clone())
                    };
                    let gate = script.new_gate.clone();
                    cx.spawn(async move {
                        wait_for(gate.as_deref()).await;
                        responder.respond(response)
                    })
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let recorder = recorder.clone();
                let script = script.clone();
                let sessions = sessions.clone();
                let counters = counters.clone();
                async move |request: LoadSessionRequest, responder, cx| {
                    recorder.record("session/load", &request);
                    if let Some(error) = &script.load_error {
                        return responder.respond_with_error(script_error(error));
                    }
                    if counters.loads.bump() < script.failed_loads {
                        return responder.respond_with_error(Error::internal_error());
                    }
                    let response = {
                        let mut sessions = sessions.lock().unwrap();
                        let id = request.session_id.0.to_string();
                        sessions.cwd.insert(id, request.cwd.clone());
                        LoadSessionResponse::new()
                            .config_options(sessions.config_options())
                            .modes(sessions.modes.clone())
                    };
                    let replay = match &script.replay {
                        Some(updates) => updates.iter().map(update_of).collect(),
                        None => vec![SessionUpdate::UserMessageChunk(ContentChunk::new(
                            ContentBlock::from("earlier"),
                        ))],
                    };
                    let gate = script.load_gate.clone();
                    let task_cx = cx.clone();
                    cx.spawn(async move {
                        wait_for(gate.as_deref()).await;
                        // The replay, before the response.
                        for update in replay {
                            task_cx.send_notification(SessionNotification::new(
                                request.session_id.clone(),
                                update,
                            ))?;
                        }
                        responder.respond(response)
                    })
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let recorder = recorder.clone();
                async move |request: ResumeSessionRequest, responder, _cx| {
                    recorder.record("session/resume", &request);
                    responder.respond(ResumeSessionResponse::new())
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let recorder = recorder.clone();
                let gate = script.close_gate.clone();
                async move |request: CloseSessionRequest, responder, cx| {
                    recorder.record("session/close", &request);
                    let gate = gate.clone();
                    cx.spawn(async move {
                        wait_for(gate.as_deref()).await;
                        responder.respond(CloseSessionResponse::new())
                    })
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let recorder = recorder.clone();
                let sessions = sessions.clone();
                let gate = script.config_gate.clone();
                let refused = script.refused_values.clone();
                async move |request: SetSessionConfigOptionRequest, responder, cx| {
                    recorder.record("session/set_config_option", &request);
                    if (request.value.as_value_id())
                        .is_some_and(|value| refused.iter().any(|refused| value.0.as_ref() == refused))
                    {
                        return responder.respond_with_error(Error::internal_error());
                    }
                    let mut sessions = sessions.lock().unwrap();
                    let value = request.value.as_value_id().cloned();
                    for option in &mut sessions.config {
                        if option.id == request.config_id
                            && let (SessionConfigKind::Select(select), Some(value)) =
                                (&mut option.kind, value.clone())
                        {
                            select.current_value = value;
                        }
                    }
                    let options = sessions.config.clone();
                    drop(sessions);
                    let gate = gate.clone();
                    cx.spawn(async move {
                        wait_for(gate.as_deref()).await;
                        responder.respond(SetSessionConfigOptionResponse::new(options))
                    })
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let recorder = recorder.clone();
                let sessions = sessions.clone();
                let gate = script.mode_gate.clone();
                let refused = script.refused_values.clone();
                async move |request: SetSessionModeRequest, responder, cx| {
                    recorder.record("session/set_mode", &request);
                    if refused.iter().any(|refused| request.mode_id.0.as_ref() == refused) {
                        return responder.respond_with_error(Error::internal_error());
                    }
                    if let Some(modes) = &mut sessions.lock().unwrap().modes {
                        modes.current_mode_id = request.mode_id.clone();
                    }
                    let gate = gate.clone();
                    cx.spawn(async move {
                        wait_for(gate.as_deref()).await;
                        responder.respond(SetSessionModeResponse::new())
                    })
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_notification(
            {
                let recorder = recorder.clone();
                let counters = counters.clone();
                async move |notification: CancelNotification, _cx| {
                    recorder.record("session/cancel", &notification);
                    counters.cancels.bump();
                    Ok(())
                }
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            {
                let recorder = recorder.clone();
                async move |request: PromptRequest, responder, cx| {
                    recorder.record("session/prompt", &request);
                    let index = counters.prompts.bump();
                    let turn = script.turns.get(index).cloned().unwrap_or_default();
                    let session = request.session_id.0.to_string();
                    let seen = counters.cancels.get();
                    let cwd = sessions.lock().unwrap().cwd.get(&session).cloned();
                    let recorder = recorder.clone();
                    let counters = counters.clone();
                    let task_cx = cx.clone();
                    cx.spawn(async move {
                        let cx = task_cx;
                        if turn.after_previous {
                            counters.answered.at_least(index).await;
                        }
                        if let Some(kind) = &turn.auth_status {
                            send_auth_status(&cx, kind)?;
                        }
                        for text in &turn.updates {
                            cx.send_notification(SessionNotification::new(
                                session.clone(),
                                SessionUpdate::AgentMessageChunk(ContentChunk::new(
                                    ContentBlock::from(text.as_str()),
                                )),
                            ))?;
                        }
                        for update in &turn.session_updates {
                            cx.send_notification(SessionNotification::new(
                                session.clone(),
                                update_of(update),
                            ))?;
                        }
                        if let Some(host) = &turn.network {
                            ask_network(&cx, &recorder, &session, host).await;
                        }
                        if let Some(path) = &turn.edit {
                            let call = ToolCallUpdate::new(
                                "edit",
                                ToolCallUpdateFields::new().title("Edit").kind(ToolKind::Edit).raw_input(
                                    json!({ "file_path": path, "old_string": "a", "new_string": "b" }),
                                ),
                            );
                            ask_call(&cx, &recorder, &session, call, None, permission_options(true)).await;
                        }
                        if let Some(bash) = &turn.bash {
                            run_bash(&cx, &recorder, &session, bash, cwd.as_deref()).await?;
                        }
                        if let Some(code) = turn.exit {
                            eprintln!("fake agent: exiting mid-turn with {code}");
                            let _ = std::io::stderr().flush();
                            std::process::exit(code);
                        }
                        if turn.hang_up {
                            eprintln!("fake agent: hanging up");
                            let _ = std::io::stderr().flush();
                            hang_up();
                            futures::future::pending::<()>().await;
                        }
                        if let Some(error) = &turn.error {
                            counters.answered.bump();
                            return responder.respond_with_error(script_error(error));
                        }
                        if let Some(tool) = turn.permission.clone() {
                            if turn.wait_for_cancel {
                                let (ask_cx, ask_recorder) = (cx.clone(), recorder.clone());
                                let (session, expect) = (session.clone(), turn.expect.clone());
                                let reject = !turn.no_reject;
                                cx.spawn(async move {
                                    let expect = expect.as_deref();
                                    ask(&ask_cx, &ask_recorder, &session, &tool, expect, reject)
                                        .await;
                                    Ok(())
                                })?;
                            } else {
                                let expect = turn.expect.as_deref();
                                ask(&cx, &recorder, &session, &tool, expect, !turn.no_reject).await;
                            }
                        }
                        let stop = if turn.wait_for_cancel {
                            counters.cancels.at_least(seen + 1).await;
                            for update in &turn.after_cancel {
                                cx.send_notification(SessionNotification::new(
                                    session.clone(),
                                    update_of(update),
                                ))?;
                            }
                            wait_for(turn.cancel_gate.as_deref()).await;
                            StopReason::Cancelled
                        } else {
                            stop_reason(turn.stop.as_deref())
                        };
                        if let Some(tool) = &turn.late_permission {
                            counters.prompts.at_least(index + 2).await;
                            ask(&cx, &recorder, &session, tool, None, true).await;
                        }
                        let responded = responder.respond(PromptResponse::new(stop));
                        counters.answered.bump();
                        responded
                    })
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_to(transport)
        .await
}

/// The sessions opened, and the configuration they share.
struct Sessions {
    /// How many `session/new`s were answered.
    opened: usize,
    /// Each session's `cwd`, as last opened or loaded: where its Bash runs.
    cwd: std::collections::HashMap<String, PathBuf>,
    config: Vec<SessionConfigOption>,
    modes: Option<SessionModeState>,
}

impl Sessions {
    fn new(script: &Script) -> Self {
        fn parse<T: serde::de::DeserializeOwned>(what: &str, value: &Value) -> T {
            serde_json::from_value(value.clone())
                .unwrap_or_else(|err| panic!("the script's {what}: {err}"))
        }
        Self {
            opened: 0,
            cwd: std::collections::HashMap::new(),
            config: (script.config_options.iter())
                .map(|option| parse("config option", option))
                .collect(),
            modes: script.modes.as_ref().map(|modes| parse("modes", modes)),
        }
    }

    fn config_options(&self) -> Option<Vec<SessionConfigOption>> {
        (!self.config.is_empty()).then(|| self.config.clone())
    }
}

/// A script's update, as the protocol's.
fn update_of(update: &Value) -> SessionUpdate {
    serde_json::from_value(update.clone())
        .unwrap_or_else(|err| panic!("the script's update {update}: {err}"))
}

/// Records what the process tests read back: its environment, arguments,
/// working directory and pid.
fn record_start(recorder: &Recorder, args: &[String]) {
    let variable = |name: &str| std::env::var(name).ok();
    recorder.push(
        "started",
        json!({
            "env": {
                "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": variable("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS"),
                "CLAUDE_CODE_EXECUTABLE": variable("CLAUDE_CODE_EXECUTABLE"),
            },
            "args": args,
            "cwd": std::env::current_dir().ok(),
            "pid": std::process::id(),
        }),
    );
}

/// The process's stdin and stdout as the crate's line transport: a thread
/// reads stdin's lines, and another writes the outgoing ones to stdout.
fn stdio() -> Lines<
    impl futures::Sink<String, Error = std::io::Error> + Send + 'static,
    impl futures::Stream<Item = std::io::Result<String>> + Send + 'static,
> {
    let (incoming_tx, incoming_rx) = mpsc::unbounded();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let end = line.is_err();
            if incoming_tx.unbounded_send(line).is_err() || end {
                break;
            }
        }
    });
    let (outgoing_tx, mut outgoing_rx) = mpsc::unbounded::<String>();
    std::thread::spawn(move || {
        let mut stdout = std::io::stdout().lock();
        while let Some(line) = async_io::block_on(outgoing_rx.next()) {
            if writeln!(stdout, "{line}")
                .and_then(|()| stdout.flush())
                .is_err()
            {
                break;
            }
        }
    });
    let outgoing =
        outgoing_tx.sink_map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe));
    Lines::new(outgoing, incoming_rx)
}

#[allow(dead_code)] // Tests include this file as a module, without `main`.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run(&args);
}

/// Plays the script `args` name (inline JSON, or a file's path) on this
/// process's stdin and stdout, as the binary does, until the client's side
/// closes, then lingers if the script says so.
pub(crate) fn run(args: &[String]) {
    let script = args
        .iter()
        .find(|arg| !arg.starts_with("--"))
        .map(|arg| {
            let text = if arg.starts_with('{') {
                arg.clone()
            } else {
                std::fs::read_to_string(arg).unwrap_or_else(|err| panic!("reading {arg}: {err}"))
            };
            serde_json::from_str::<Script>(&text).unwrap_or_else(|err| panic!("the script: {err}"))
        })
        .unwrap_or_default();
    let recorder = Recorder::open(script.record.as_ref());
    record_start(&recorder, args);
    {
        let mut stderr = std::io::stderr().lock();
        if let Some((byte, count)) = script.stderr_fill {
            let _ = stderr.write_all(&vec![byte; count]);
        }
        let _ = stderr.write_all(&script.stderr_bytes);
        for line in &script.stderr {
            let _ = writeln!(stderr, "{line}");
        }
        let _ = stderr.flush();
    }
    if script.spawn_child {
        let child = std::process::Command::new("sleep")
            .arg("300")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("starting the child");
        recorder.push("child", json!({ "pid": child.id() }));
        // Never waited for: it lives until its process group is killed.
        std::mem::forget(child);
    }
    let linger = script.linger;
    let served = async_io::block_on(serve(stdio(), script));
    if let Err(err) = served {
        eprintln!("fake agent: {err}");
    }
    if linger {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }
}
