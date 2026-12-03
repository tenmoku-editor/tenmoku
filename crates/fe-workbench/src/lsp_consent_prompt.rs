//! The prompt for an extension's language server waiting on the user's
//! consent ([`crate::lsp_consent`]; extensions record §1): one native
//! prompt at a time, in the active window, showing what the server would
//! run: its resolved executable, every argument, its environment, a warning
//! for an interpreter and what changed since the last grant.
//!
//! Windows don't ask twice: a server one window is asking about isn't
//! offered to another, and a window asks about one at a time, whether by
//! itself or from the extensions list ([`ask_in`]). A prompt closed without
//! a choice (its window closed) leaves the server pending, and the next
//! window to be active asks again. A server the user declined isn't asked
//! about again until its invocation changes, unless the extensions list
//! asks.
//!
//! What a project settings file waits for consent to
//! ([`crate::lsp_consent::project`]), a server's command, its Python
//! environment or the files a server runs, is asked about the same way,
//! worded for the file, and only in a window whose root has that file.
//!
//! So is an extension's debug adapter ([`crate::debug_consent`]), after the
//! servers. One with a part that can't be read can't be allowed, and its
//! prompt says so and offers only Don't Allow.
//!
//! So is a project's task or launch configuration that a start waits on
//! ([`crate::run_consent`]), in the window that started it, active or not,
//! ahead of the servers: the user is waiting for it.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
};

use gpui::{App, Context, Global, PromptLevel, SharedString, Subscription, Window, WindowId};
use kiln_l10n::tr;

use crate::lsp_consent::ProjectInvocation;
use crate::lsp_consent::project::{
    PendingProjectConsent, ProjectConsent, ServerChange, Subject, decline_project_server,
    grant_project_server, pending_project_consents,
};
use crate::run_consent::{self, Question, RunConsent, Runs};
use crate::{
    DebugConsent, ExtensionConsent, Invocation, PendingAdapterConsent, PendingConsent, Workbench,
    debug_consent, decline_extension_adapter, decline_extension_server, grant_extension_adapter,
    grant_extension_server, pending_adapter_consents, pending_extension_consents,
};

/// The prompt's buttons, each with whether it allows: an answer is matched
/// by its button's index, never its title. What can't be allowed has no
/// Allow.
fn buttons(pending: &Waiting) -> Vec<(bool, SharedString)> {
    let mut buttons = Vec::new();
    if pending.can_be_allowed() {
        buttons.push((true, tr!("workbench-extensions-allow")));
    }
    buttons.push((false, tr!("workbench-extensions-dont-allow")));
    buttons
}

/// A server by its extension's canonical directory and its name, or by its
/// project settings file and its name.
pub(crate) type ServerKey = (PathBuf, String);

/// What a prompt is about, as windows keep from asking twice: an
/// extension's debug adapter may share its name with one of its servers.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum AskKey {
    /// A server, or a held start by its file and its entry's name.
    Server(ServerKey),
    /// A debug adapter by its extension's canonical directory and its name.
    Adapter(ServerKey),
}

/// What waits for consent: an extension's server or debug adapter, a
/// project file's server, or a start of a project's task or launch
/// configuration.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Waiting {
    Extension(Box<PendingConsent>),
    Adapter(Box<PendingAdapterConsent>),
    Project(PendingProjectConsent),
    Run(Box<Question>),
}

impl Waiting {
    fn key(&self) -> AskKey {
        match self {
            Self::Extension(pending) => AskKey::Server(server_key(pending)),
            Self::Adapter(pending) => adapter_key(pending),
            Self::Project(pending) => AskKey::Server(pending.key()),
            Self::Run(question) => AskKey::Server(question.key()),
        }
    }

    /// Whether the user may allow it: not a debug adapter some of which
    /// couldn't be read, whose grant would be refused and asked for again.
    fn can_be_allowed(&self) -> bool {
        match self {
            Self::Adapter(pending) => debug_consent::verifiable(&pending.invocation),
            Self::Extension(_) | Self::Project(_) | Self::Run(_) => true,
        }
    }
}

/// `pending`'s server.
pub(crate) fn server_key(pending: &PendingConsent) -> ServerKey {
    (pending.extension_dir.clone(), pending.server.clone())
}

fn adapter_key(pending: &PendingAdapterConsent) -> AskKey {
    AskKey::Adapter((pending.extension_dir.clone(), pending.adapter.clone()))
}

/// What some window is asking about, and the window.
#[derive(Default)]
struct Asking(HashMap<AskKey, WindowId>);

impl Global for Asking {}

/// A workbench's follow of the pending consents.
pub(crate) struct ConsentPrompt {
    _subscriptions: [Subscription; 5],
}

impl ConsentPrompt {
    /// Asks when `window` becomes active and when the consents change, and
    /// once the workbench exists.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workbench>) -> Self {
        let activation = cx.observe_window_activation(window, |workbench, window, cx| {
            if window.is_window_active() {
                // Looks again at the links the adapters were worked out
                // through, so a change to one is asked about. Only here:
                // the look has them worked out again, which the observer
                // below hears of before that's done.
                pending_adapter_consents(cx);
            }
            let project = workbench.lsp_project_path();
            ask_in(window, cx, Ask::Undecided, project.as_deref());
        });
        let changed = cx.observe_global_in::<ExtensionConsent>(window, |workbench, window, cx| {
            let project = workbench.lsp_project_path();
            ask_in(window, cx, Ask::Undecided, project.as_deref());
        });
        let adapters = cx.observe_global_in::<DebugConsent>(window, |workbench, window, cx| {
            let project = workbench.lsp_project_path();
            ask_in(window, cx, Ask::Undecided, project.as_deref());
        });
        cx.default_global::<ProjectConsent>();
        let project_changed =
            cx.observe_global_in::<ProjectConsent>(window, |workbench, window, cx| {
                let project = workbench.lsp_project_path();
                ask_in(window, cx, Ask::Undecided, project.as_deref());
            });
        cx.default_global::<RunConsent>();
        let run_waiting = cx.observe_global_in::<RunConsent>(window, |workbench, window, cx| {
            let project = workbench.lsp_project_path();
            ask_in(window, cx, Ask::Undecided, project.as_deref());
        });
        cx.defer_in(window, |workbench, window, cx| {
            let project = workbench.lsp_project_path();
            ask_in(window, cx, Ask::Undecided, project.as_deref());
        });
        Self {
            _subscriptions: [activation, changed, adapters, project_changed, run_waiting],
        }
    }
}

/// Which servers a window asks about, one after another.
pub(crate) enum Ask {
    /// Each waiting for a first decision: the window's held starts, then,
    /// while the window is active, the extensions' servers, their debug
    /// adapters and the window's project file's servers.
    Undecided,
    /// These, in order, each while it waits, undecided or declined: the
    /// extensions list's, for one extension.
    These(VecDeque<ServerKey>),
}

/// Asks in `window`, whose root's project settings file is `project`, about
/// the next server of `ask` that waits for a decision now and that no
/// window is asking about, unless `window` is asking about one already;
/// once that's answered, about the next. Returns whether it asked. Not to
/// be called while a workbench is being updated by anything but this
/// window's own view.
pub(crate) fn ask_in(
    window: &mut Window,
    cx: &mut App,
    mut ask: Ask,
    project: Option<&Path>,
) -> bool {
    let Some(pending) = next_waiting(window, cx, &mut ask, project) else {
        return false;
    };
    ask_waiting(window, cx, pending, ask, project.map(Path::to_owned));
    true
}

/// The next extension's server of `ask` that `window` may ask about now,
/// as [`ask_in`] chooses, taken from `ask`.
pub(crate) fn next_to_ask(window: &Window, cx: &mut App, ask: &mut Ask) -> Option<PendingConsent> {
    match next_waiting(window, cx, ask, None)? {
        Waiting::Extension(pending) => Some(*pending),
        Waiting::Adapter(_) | Waiting::Project(_) | Waiting::Run(_) => None,
    }
}

/// Asks in `window` about `pending`, which [`next_to_ask`] gave, then about
/// the rest of `ask` once it's answered.
pub(crate) fn ask_about(window: &mut Window, cx: &mut App, pending: PendingConsent, ask: Ask) {
    let pending = Waiting::Extension(Box::new(pending));
    ask_waiting(window, cx, pending, ask, None);
}

/// The next server of `ask` that `window`, whose root's project settings
/// file is `project`, may ask about now, as [`ask_in`] chooses, taken from
/// `ask`.
fn next_waiting(
    window: &Window,
    cx: &mut App,
    ask: &mut Ask,
    project: Option<&Path>,
) -> Option<Waiting> {
    let open: Vec<WindowId> = cx
        .windows()
        .iter()
        .map(|handle| handle.window_id())
        .collect();
    let me = window.window_handle().window_id();
    let asking = cx.default_global::<Asking>();
    // A window that closed mid-prompt asks no more.
    asking.0.retain(|_, window| open.contains(window));
    if asking.0.values().any(|window| *window == me) {
        return None;
    }
    let asked: HashSet<AskKey> = asking.0.keys().cloned().collect();
    let servers: HashSet<ServerKey> = (asked.iter())
        .filter_map(|key| match key {
            AskKey::Server(key) => Some(key.clone()),
            AskKey::Adapter(_) => None,
        })
        .collect();
    // A held start is this window's own, whether or not it's active; a
    // server is asked about in the active one.
    if matches!(ask, Ask::Undecided) {
        if let Some(question) = run_consent::waiting(me, &servers, cx) {
            return Some(Waiting::Run(Box::new(question)));
        }
        if !window.is_window_active() {
            return None;
        }
    }
    let waiting = pending_extension_consents(cx);
    let free = |pending: &&PendingConsent| !servers.contains(&server_key(pending));
    let next = match ask {
        Ask::Undecided => waiting
            .iter()
            .filter(free)
            .find(|pending| !pending.declined),
        Ask::These(keys) => std::iter::from_fn(|| keys.pop_front())
            .find_map(|key| waiting.iter().filter(free).find(|p| server_key(p) == key)),
    };
    if let Some(next) = next {
        return Some(Waiting::Extension(Box::new(next.clone())));
    }
    if !matches!(ask, Ask::Undecided) {
        return None;
    }
    let adapter =
        debug_consent::undecided_adapter(cx, |pending| !asked.contains(&adapter_key(pending)));
    if let Some(adapter) = adapter {
        return Some(Waiting::Adapter(Box::new(adapter)));
    }
    let project = project?;
    pending_project_consents(cx)
        .into_iter()
        .find(|pending| {
            pending.file == project && !pending.declined && !servers.contains(&pending.key())
        })
        .map(Waiting::Project)
}

/// Asks in `window`, whose root's project settings file is `project`,
/// about `pending`, which [`next_waiting`] gave, then about the rest of
/// `ask` once it's answered.
fn ask_waiting(
    window: &mut Window,
    cx: &mut App,
    pending: Waiting,
    ask: Ask,
    project: Option<PathBuf>,
) {
    let me = window.window_handle().window_id();
    let key = pending.key();
    cx.default_global::<Asking>().0.insert(key.clone(), me);
    let (question, detail) = match &pending {
        Waiting::Extension(pending) => consent_prompt_text(pending),
        Waiting::Adapter(pending) => adapter_prompt_text(pending),
        Waiting::Project(pending) => project_prompt_text(pending),
        Waiting::Run(question) => run_prompt_text(question),
    };
    let buttons = buttons(&pending);
    let titles: Vec<&str> = buttons.iter().map(|(_, title)| title.as_ref()).collect();
    let answer = window.prompt(PromptLevel::Warning, &question, Some(&detail), &titles, cx);
    let allows: Vec<bool> = buttons.iter().map(|(allows, _)| *allows).collect();
    window
        .spawn(cx, async move |cx| {
            let answer = answer.await.ok();
            // Outside any update of a workbench: a decision hands the
            // servers to every window's managers.
            cx.update(|window, cx| {
                cx.global_mut::<Asking>().0.remove(&key);
                let Some(allowed) = answer.and_then(|button| allows.get(button).copied()) else {
                    return;
                };
                match (&pending, allowed) {
                    (Waiting::Extension(pending), true) => grant_extension_server(cx, pending),
                    (Waiting::Extension(pending), false) => decline_extension_server(cx, pending),
                    (Waiting::Adapter(pending), true) => grant_extension_adapter(cx, pending),
                    (Waiting::Adapter(pending), false) => decline_extension_adapter(cx, pending),
                    (Waiting::Project(pending), true) => grant_project_server(cx, pending),
                    (Waiting::Project(pending), false) => decline_project_server(cx, pending),
                    (Waiting::Run(question), allowed) => run_consent::decide(cx, question, allowed),
                }
                .ok();
                ask_in(window, cx, ask, project.as_deref());
            })
            .ok();
        })
        .detach();
}

/// The question and the detail the prompt shows for `pending`. Each
/// paragraph and each line is a whole message.
pub(crate) fn consent_prompt_text(pending: &PendingConsent) -> (String, String) {
    let question = tr!(
        "workbench-extensions-lsp-consent-question",
        name = pending.extension_name.as_str()
    );
    let mut detail = tr!(
        "workbench-extensions-lsp-consent-header",
        id = pending.extension_id.as_str(),
        version = pending.extension_version.as_str(),
        license = pending.extension_license.as_str(),
        dir = pending.extension_dir.display().to_string(),
        server = pending.server.as_str(),
        languages = pending.languages.join(", ")
    )
    .to_string();
    detail.push_str("\n\n");
    let invocation = &pending.invocation;
    push_invocations(&mut detail, pending.previous.as_ref(), invocation);
    let scripts = (invocation.script_hashes.values()).filter_map(|hashed| {
        // "<sha256> <canonical path>"
        let (hash, path) = hashed.split_once(' ')?;
        let named = [
            crate::lsp_consent::DIRECTORY,
            crate::lsp_consent::UNRESOLVED,
            crate::lsp_consent::REFUSED,
        ];
        let path = path.split_once('\0').map_or(path, |(path, _)| path);
        (!named.contains(&hash)).then_some(path)
    });
    push_scripts(&mut detail, invocation, scripts);
    detail.push_str("\n\n");
    detail.push_str(&tr!("workbench-extensions-lsp-consent-footer"));
    (question.into(), detail)
}

/// The question and the detail the prompt shows for an extension's debug
/// adapter, as [`consent_prompt_text`] does for its server.
pub(crate) fn adapter_prompt_text(pending: &PendingAdapterConsent) -> (String, String) {
    let name = shown(&pending.extension_name);
    let invocation = &pending.invocation;
    let verifiable = debug_consent::verifiable(invocation);
    let question = match verifiable {
        true => tr!("workbench-debug-consent-question", name = name),
        false => tr!("workbench-debug-consent-unverifiable-question", name = name),
    };
    let mut detail = tr!(
        "workbench-debug-consent-header",
        id = shown(&pending.extension_id),
        version = pending.extension_version.as_str(),
        license = shown(&pending.extension_license),
        dir = shown(&pending.extension_dir.display().to_string()),
        adapter = shown(&pending.adapter)
    )
    .to_string();
    if !pending.languages.is_empty() {
        detail.push('\n');
        detail.push_str(&tr!(
            "workbench-debug-consent-languages",
            languages = shown(&pending.languages.join(", "))
        ));
    }
    detail.push_str("\n\n");
    // A package whose files changed may run the same command line.
    let same_command = |previous: &Invocation| {
        previous.command == invocation.command
            && previous.args == invocation.args
            && previous.env == invocation.env
    };
    let previous = match &pending.previous {
        Some(previous) if same_command(previous) => {
            detail.push_str(&tr!("workbench-debug-consent-files-changed"));
            detail.push('\n');
            None
        }
        previous => previous.as_ref(),
    };
    push_invocations(&mut detail, previous, invocation);
    let scripts = debug_consent::hashed_files(invocation);
    push_scripts(&mut detail, invocation, scripts);
    detail.push_str("\n\n");
    detail.push_str(&match verifiable {
        true => tr!("workbench-debug-consent-footer"),
        false => tr!("workbench-debug-consent-unverifiable-footer"),
    });
    (question.into(), detail)
}

/// What `previous`, if anything, ran before, then what `now` runs.
fn push_invocations(detail: &mut String, previous: Option<&Invocation>, now: &Invocation) {
    if let Some(previous) = previous {
        detail.push_str(&tr!("workbench-extensions-lsp-consent-changed"));
        detail.push('\n');
        detail.push_str(&invocation_text(previous));
        detail.push('\n');
        detail.push_str(&tr!("workbench-extensions-lsp-consent-now"));
        detail.push('\n');
    }
    detail.push_str(&invocation_text(now));
}

/// The warning for an `invocation` that's an interpreter, and its
/// `scripts`.
fn push_scripts<'a>(
    detail: &mut String,
    invocation: &Invocation,
    scripts: impl Iterator<Item = &'a str>,
) {
    if !invocation.runs_arbitrary_code() {
        return;
    }
    let program = invocation.command.file_name().map_or_else(
        || invocation.command.to_string_lossy(),
        |name| name.to_string_lossy(),
    );
    detail.push('\n');
    detail.push_str(&tr!(
        "workbench-extensions-lsp-consent-interpreter",
        program = shown(&program)
    ));
    for path in scripts {
        detail.push('\n');
        detail.push_str(&tr!(
            "workbench-extensions-lsp-consent-script",
            path = shown(path)
        ));
    }
}

/// `invocation`'s executable, arguments and environment, a line each.
fn invocation_text(invocation: &Invocation) -> String {
    let runs = tr!(
        "workbench-extensions-lsp-consent-runs",
        command = shown(&invocation.command.display().to_string())
    );
    let (args, env) = shown_lines(&invocation.args, &invocation.env);
    lines_text(runs, &args, &env)
}

/// `args` and `env`, each [`shown`].
fn shown_lines(
    args: &[String],
    env: &BTreeMap<String, String>,
) -> (Vec<String>, BTreeMap<String, String>) {
    let args = args.iter().map(|arg| shown(arg)).collect();
    let env = (env.iter())
        .map(|(name, value)| (shown(name), shown(value)))
        .collect();
    (args, env)
}

/// The `runs` line, then a line for each argument in `args` and each
/// variable in `env`, indented.
fn lines_text(
    runs: impl std::fmt::Display,
    args: &[String],
    env: &BTreeMap<String, String>,
) -> String {
    let mut lines = vec![runs.to_string()];
    for arg in args {
        lines.push(tr!("workbench-extensions-lsp-consent-argument", arg = arg).to_string());
    }
    for (name, value) in env {
        lines.push(
            tr!(
                "workbench-extensions-lsp-consent-environment",
                name = name,
                value = value
            )
            .to_string(),
        );
    }
    lines.iter().map(|line| indented(line)).collect()
}

/// `line` of what runs, indented, as a prompt lists it.
fn indented(line: &str) -> String {
    format!("  {}\n", line)
}

/// The question and the detail the prompt shows for what a project
/// settings file's `pending` asks, as [`consent_prompt_text`] does for an
/// extension's server.
pub(crate) fn project_prompt_text(pending: &PendingProjectConsent) -> (String, String) {
    let question = tr!(
        "workbench-extensions-lsp-consent-project-question",
        file = pending.file.display().to_string()
    );
    let (detail, footer) = match &pending.subject {
        Subject::Server(change) => (
            server_change_text(change),
            tr!("workbench-extensions-lsp-consent-footer"),
        ),
        Subject::Environment {
            environment,
            previous,
            ..
        } => {
            let line = |environment: &str| {
                let line = tr!(
                    "workbench-extensions-lsp-consent-python-environment",
                    environment = environment
                );
                format!("  {}\n", line)
            };
            let mut detail =
                tr!("workbench-extensions-lsp-consent-project-environment-header").to_string();
            detail.push_str("\n\n");
            if let Some(previous) = previous {
                push_before(&mut detail, &line(previous));
            }
            detail.push_str(&line(environment));
            (
                detail,
                tr!("workbench-extensions-lsp-consent-project-footer"),
            )
        }
        Subject::Files {
            server,
            runs,
            changed,
            ..
        } => {
            let mut detail = tr!(
                "workbench-extensions-lsp-consent-project-files-header",
                server = server.as_str()
            )
            .to_string();
            detail.push_str("\n\n");
            detail.push_str(&project_invocation_text(server, runs));
            for path in changed {
                let line = tr!("workbench-extensions-lsp-consent-changed-file", path = path);
                detail.push_str(&format!("  {}\n", line));
            }
            push_interpreter(&mut detail, runs);
            (
                detail,
                tr!("workbench-extensions-lsp-consent-project-footer"),
            )
        }
    };
    (question.into(), format!("{}\n\n{}", detail, footer))
}

/// The question and the detail the prompt shows for a held start of a
/// project's task or launch configuration, as [`consent_prompt_text`] does
/// for an extension's server.
pub(crate) fn run_prompt_text(question: &Question) -> (String, String) {
    let subject = &question.subject;
    let file = shown(&question.folder.join(subject.file).display().to_string());
    let name = shown(&subject.name);
    let asked = if subject.runs.adapter.is_some() {
        tr!(
            "workbench-extensions-run-consent-launch-question",
            file = file,
            name = name
        )
    } else {
        tr!(
            "workbench-extensions-run-consent-task-question",
            file = file,
            name = name
        )
    };
    let mut detail = tr!("workbench-extensions-run-consent-header").to_string();
    detail.push_str("\n\n");
    if let Some(previous) = &question.previous {
        push_before(&mut detail, &runs_text(previous));
    }
    detail.push_str(&runs_text(&subject.runs));
    if let Some(program) = &subject.runs.program {
        let runs = ProjectInvocation {
            command: Some(shown(program)),
            ..ProjectInvocation::default()
        };
        push_interpreter(&mut detail, &runs);
    }
    let footer = tr!("workbench-extensions-lsp-consent-project-footer");
    (asked.into(), format!("{}\n\n{}", detail, footer))
}

/// `text` from a project's file or an extension as a prompt shows it: no character of it
/// can start a line of its own, or reorder one.
fn shown(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    text.chars()
        .map(|c| match hidden(c) {
            true => c.escape_default().to_string(),
            false => c.to_string(),
        })
        .collect()
}

/// All of what `runs` says an entry runs, a line each.
fn runs_text(runs: &Runs) -> String {
    let program = runs.program.as_deref().map(|program| {
        let command = shown(program);
        tr!("workbench-extensions-lsp-consent-runs", command = command)
    });
    // What it starts with: a shell line, a program, or a configuration's
    // adapter, then its program.
    let mut head = Vec::new();
    if let Some(line) = &runs.shell {
        let command = shown(line);
        head.push(tr!(
            "workbench-extensions-run-consent-shell",
            command = command
        ));
    }
    if let Some(adapter) = &runs.adapter {
        let adapter = shown(adapter);
        head.push(tr!(
            "workbench-extensions-run-consent-adapter",
            adapter = adapter
        ));
    }
    head.extend(program);
    if runs.attach {
        head.push(tr!("workbench-extensions-run-consent-attach"));
    }
    let (args, env) = shown_lines(&runs.args, &runs.env);
    let last = head.pop().unwrap_or_default();
    let mut text: String = head.iter().map(|line| indented(line)).collect();
    text.push_str(&lines_text(last, &args, &env));
    let folder = match runs.cwd.as_str() {
        "" => ".".to_owned(),
        cwd => shown(cwd),
    };
    let folder = tr!("workbench-extensions-run-consent-folder", folder = folder);
    text.push_str(&indented(&folder));
    if let Some(task) = &runs.pre_launch_task {
        let task = shown(task);
        let line = tr!("workbench-extensions-run-consent-pre-launch", task = task);
        text.push_str(&indented(&line));
    }
    if let Some(settings) = &runs.adapter_args {
        let settings = shown(settings);
        let line = tr!(
            "workbench-extensions-run-consent-adapter-settings",
            settings = settings
        );
        text.push_str(&indented(&line));
    }
    text
}

/// A project file's server's changed command, arguments or environment.
fn server_change_text(change: &ServerChange) -> String {
    let mut detail = tr!(
        "workbench-extensions-lsp-consent-project-header",
        server = change.server.as_str()
    )
    .to_string();
    detail.push_str("\n\n");
    // What it runs in all (`runs`, `ran`): the settings over its built-in
    // or extension server.
    if let Some(ran) = &change.ran {
        push_before(&mut detail, &project_invocation_text(&change.server, ran));
    }
    detail.push_str(&project_invocation_text(&change.server, &change.runs));
    push_interpreter(&mut detail, &change.runs);
    detail
}

/// What was allowed before, `before`, ahead of what's asked now.
fn push_before(detail: &mut String, before: &str) {
    detail.push_str(&tr!("workbench-extensions-lsp-consent-project-changed"));
    detail.push('\n');
    detail.push_str(before);
    detail.push('\n');
    detail.push_str(&tr!("workbench-extensions-lsp-consent-now"));
    detail.push('\n');
}

/// What `server` runs as `invocation`, a line each. Only a server with no
/// built-in or extension server has no command.
fn project_invocation_text(server: &str, invocation: &ProjectInvocation) -> String {
    let runs = match &invocation.command {
        Some(command) => tr!("workbench-extensions-lsp-consent-runs", command = command),
        None => tr!(
            "workbench-extensions-lsp-consent-runs-usual",
            server = server
        ),
    };
    lines_text(
        runs,
        invocation.args.as_deref().unwrap_or_default(),
        &invocation.env.clone().unwrap_or_default(),
    )
}

/// The warning for a `runs` that's an interpreter.
fn push_interpreter(detail: &mut String, runs: &ProjectInvocation) {
    if !runs.runs_arbitrary_code() {
        return;
    }
    let command = Path::new(runs.command.as_deref().unwrap_or_default());
    let program = command
        .file_name()
        .map_or_else(|| command.to_string_lossy(), |name| name.to_string_lossy());
    detail.push('\n');
    detail.push_str(&tr!(
        "workbench-extensions-lsp-consent-interpreter",
        program = program
    ));
}

#[cfg(test)]
#[path = "lsp_consent_prompt_tests.rs"]
mod lsp_consent_prompt_tests;
