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
    ExtensionConsent, Invocation, PendingConsent, Workbench, decline_extension_server,
    grant_extension_server, pending_extension_consents,
};

/// The prompt's buttons, and the indexes of the answers: an answer is
/// matched by its button's index, never its title.
fn buttons() -> [SharedString; 2] {
    [
        tr!("workbench-extensions-allow"),
        tr!("workbench-extensions-dont-allow"),
    ]
}
const ALLOW: usize = 0;
const DONT_ALLOW: usize = 1;

/// A server by its extension's canonical directory and its name, or by its
/// project settings file and its name.
pub(crate) type ServerKey = (PathBuf, String);

/// What waits for consent: an extension's server, a project file's, or a
/// start of a project's task or launch configuration.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Waiting {
    Extension(Box<PendingConsent>),
    Project(PendingProjectConsent),
    Run(Box<Question>),
}

impl Waiting {
    fn key(&self) -> ServerKey {
        match self {
            Self::Extension(pending) => server_key(pending),
            Self::Project(pending) => pending.key(),
            Self::Run(question) => question.key(),
        }
    }
}

/// `pending`'s server.
pub(crate) fn server_key(pending: &PendingConsent) -> ServerKey {
    (pending.extension_dir.clone(), pending.server.clone())
}

/// The servers some window is asking about, and the window.
#[derive(Default)]
struct Asking(HashMap<ServerKey, WindowId>);

impl Global for Asking {}

/// A workbench's follow of the pending consents.
pub(crate) struct ConsentPrompt {
    _subscriptions: [Subscription; 4],
}

impl ConsentPrompt {
    /// Asks when `window` becomes active and when the consents change, and
    /// once the workbench exists.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workbench>) -> Self {
        let activation = cx.observe_window_activation(window, |workbench, window, cx| {
            let project = workbench.lsp_project_path();
            ask_in(window, cx, Ask::Undecided, project.as_deref());
        });
        let changed = cx.observe_global_in::<ExtensionConsent>(window, |workbench, window, cx| {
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
            _subscriptions: [activation, changed, project_changed, run_waiting],
        }
    }
}

/// Which servers a window asks about, one after another.
pub(crate) enum Ask {
    /// Each waiting for a first decision: the window's held starts, then,
    /// while the window is active, the extensions' servers and the window's
    /// project file's.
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
        Waiting::Project(_) | Waiting::Run(_) => None,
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
    let asked: HashSet<ServerKey> = asking.0.keys().cloned().collect();
    // A held start is this window's own, whether or not it's active; a
    // server is asked about in the active one.
    if matches!(ask, Ask::Undecided) {
        if let Some(question) = run_consent::waiting(me, &asked, cx) {
            return Some(Waiting::Run(Box::new(question)));
        }
        if !window.is_window_active() {
            return None;
        }
    }
    let waiting = pending_extension_consents(cx);
    let free = |pending: &&PendingConsent| !asked.contains(&server_key(pending));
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
    let project = project?;
    pending_project_consents(cx)
        .into_iter()
        .find(|pending| {
            pending.file == project && !pending.declined && !asked.contains(&pending.key())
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
        Waiting::Project(pending) => project_prompt_text(pending),
        Waiting::Run(question) => run_prompt_text(question),
    };
    let buttons = buttons();
    let answer = window.prompt(
        PromptLevel::Warning,
        &question,
        Some(&detail),
        &buttons.each_ref().map(|button| button.as_ref()),
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            let answer = answer.await.ok();
            // Outside any update of a workbench: a decision hands the
            // servers to every window's managers.
            cx.update(|window, cx| {
                cx.global_mut::<Asking>().0.remove(&key);
                match (answer, &pending) {
                    (Some(ALLOW), Waiting::Extension(pending)) => {
                        grant_extension_server(cx, pending).ok()
                    }
                    (Some(DONT_ALLOW), Waiting::Extension(pending)) => {
                        decline_extension_server(cx, pending).ok()
                    }
                    (Some(ALLOW), Waiting::Project(pending)) => {
                        grant_project_server(cx, pending).ok()
                    }
                    (Some(DONT_ALLOW), Waiting::Project(pending)) => {
                        decline_project_server(cx, pending).ok()
                    }
                    (Some(ALLOW), Waiting::Run(question)) => {
                        run_consent::decide(cx, question, true).ok()
                    }
                    (Some(DONT_ALLOW), Waiting::Run(question)) => {
                        run_consent::decide(cx, question, false).ok()
                    }
                    _ => return,
                };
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
    if let Some(previous) = &pending.previous {
        detail.push_str(&tr!("workbench-extensions-lsp-consent-changed"));
        detail.push('\n');
        detail.push_str(&invocation_text(previous));
        detail.push('\n');
        detail.push_str(&tr!("workbench-extensions-lsp-consent-now"));
        detail.push('\n');
    }
    detail.push_str(&invocation_text(&pending.invocation));
    let invocation = &pending.invocation;
    if invocation.runs_arbitrary_code() {
        let program = invocation.command.file_name().map_or_else(
            || invocation.command.to_string_lossy(),
            |name| name.to_string_lossy(),
        );
        detail.push('\n');
        detail.push_str(&tr!(
            "workbench-extensions-lsp-consent-interpreter",
            program = program
        ));
        for hashed in invocation.script_hashes.values() {
            // "<sha256> <canonical path>"
            if let Some((hash, path)) = hashed.split_once(' ')
                && hash != crate::lsp_consent::DIRECTORY
                && hash != crate::lsp_consent::UNRESOLVED
                && hash != crate::lsp_consent::REFUSED
            {
                let path = path.split_once('\0').map_or(path, |(path, _)| path);
                detail.push('\n');
                detail.push_str(&tr!("workbench-extensions-lsp-consent-script", path = path));
            }
        }
    }
    detail.push_str("\n\n");
    detail.push_str(&tr!("workbench-extensions-lsp-consent-footer"));
    (question.into(), detail)
}

/// `invocation`'s executable, arguments and environment, a line each.
fn invocation_text(invocation: &Invocation) -> String {
    let runs = tr!(
        "workbench-extensions-lsp-consent-runs",
        command = invocation.command.display().to_string()
    );
    lines_text(runs, &invocation.args, &invocation.env)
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

/// `text` from a project's file as a prompt shows it: no character of it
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
    let args: Vec<String> = runs.args.iter().map(|arg| shown(arg)).collect();
    let env: BTreeMap<String, String> = runs
        .env
        .iter()
        .map(|(name, value)| (shown(name), shown(value)))
        .collect();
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
