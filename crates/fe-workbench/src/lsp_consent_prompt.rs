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
//! A project settings file's server that waits for consent
//! ([`crate::lsp_consent::project`]) is asked about the same way, worded
//! for the file, and only in a window whose root has that file.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
};

use gpui::{App, Context, Global, PromptLevel, SharedString, Subscription, Window, WindowId};
use kiln_l10n::tr;

use crate::lsp_consent::project::{
    PendingProjectConsent, ProjectConsent, decline_project_server, grant_project_server,
    pending_project_consents,
};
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

/// A server waiting for consent: an extension's or a project file's.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Waiting {
    Extension(PendingConsent),
    Project(PendingProjectConsent),
}

impl Waiting {
    fn key(&self) -> ServerKey {
        match self {
            Self::Extension(pending) => server_key(pending),
            Self::Project(pending) => pending.key(),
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
    _subscriptions: [Subscription; 3],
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
        cx.defer_in(window, |workbench, window, cx| {
            let project = workbench.lsp_project_path();
            ask_in(window, cx, Ask::Undecided, project.as_deref());
        });
        Self {
            _subscriptions: [activation, changed, project_changed],
        }
    }
}

/// Which servers a window asks about, one after another.
pub(crate) enum Ask {
    /// Each waiting for a first decision, while the window is active: the
    /// extensions', then the window's project file's.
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
        Waiting::Extension(pending) => Some(pending),
        Waiting::Project(_) => None,
    }
}

/// Asks in `window` about `pending`, which [`next_to_ask`] gave, then about
/// the rest of `ask` once it's answered.
pub(crate) fn ask_about(window: &mut Window, cx: &mut App, pending: PendingConsent, ask: Ask) {
    ask_waiting(window, cx, Waiting::Extension(pending), ask, None);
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
    if matches!(ask, Ask::Undecided) && !window.is_window_active() {
        return None;
    }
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
        return Some(Waiting::Extension(next.clone()));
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
            if let Some((_, path)) = hashed.split_once(' ') {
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
    lines.iter().map(|line| format!("  {}\n", line)).collect()
}

/// The question and the detail the prompt shows for a project settings
/// file's `pending` server, as [`consent_prompt_text`] does for an
/// extension's.
pub(crate) fn project_prompt_text(pending: &PendingProjectConsent) -> (String, String) {
    let question = tr!(
        "workbench-extensions-lsp-consent-project-question",
        file = pending.file.display().to_string()
    );
    let mut detail = tr!(
        "workbench-extensions-lsp-consent-project-header",
        server = pending.server.as_str()
    )
    .to_string();
    detail.push_str("\n\n");
    // What it runs in all (`runs`, `ran`): the settings over its built-in
    // or extension server. Only a server with neither has no command.
    let text = |invocation: &crate::lsp_consent::ProjectInvocation| {
        let runs = match &invocation.command {
            Some(command) => tr!("workbench-extensions-lsp-consent-runs", command = command),
            None => tr!(
                "workbench-extensions-lsp-consent-runs-usual",
                server = pending.server.as_str()
            ),
        };
        lines_text(
            runs,
            invocation.args.as_deref().unwrap_or_default(),
            &invocation.env.clone().unwrap_or_default(),
        )
    };
    if let Some(ran) = &pending.ran {
        detail.push_str(&tr!("workbench-extensions-lsp-consent-project-changed"));
        detail.push('\n');
        detail.push_str(&text(ran));
        detail.push('\n');
        detail.push_str(&tr!("workbench-extensions-lsp-consent-now"));
        detail.push('\n');
    }
    detail.push_str(&text(&pending.runs));
    if pending.runs.runs_arbitrary_code() {
        let command = Path::new(pending.runs.command.as_deref().unwrap_or_default());
        let program = command
            .file_name()
            .map_or_else(|| command.to_string_lossy(), |name| name.to_string_lossy());
        detail.push('\n');
        detail.push_str(&tr!(
            "workbench-extensions-lsp-consent-interpreter",
            program = program
        ));
    }
    detail.push_str("\n\n");
    detail.push_str(&tr!("workbench-extensions-lsp-consent-footer"));
    (question.into(), detail)
}

#[cfg(test)]
#[path = "lsp_consent_prompt_tests.rs"]
mod lsp_consent_prompt_tests;
