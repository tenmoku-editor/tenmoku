//! GitHub sign-in for the Pull Requests panel: a token, from where a
//! developer most likely has one already, else pasted once and kept in the
//! system keychain as the chat's Anthropic key is (`chat_panel.rs`).
//!
//! - **Where it comes from** ([`resolve`]), first found: `GH_TOKEN`, then
//!   `GITHUB_TOKEN` (gh's own order); the keychain's [`TOKEN_ACCOUNT`]
//!   entry under the app id ([`keychain::service`]); `gh auth token
//!   --hostname github.com`, when `gh` resolves on the `PATH` programs are
//!   run from, run on this machine with a [`GH_DEADLINE`] and a
//!   [`GH_LIMIT`] cap. No `gh`, a non-zero exit, a timeout or too much
//!   output is no token from gh, logged, never a toast.
//! - **The cache** ([`token`]): resolved on the background executor once
//!   per window, and kept until `github.set_token` or `github.clear_token`
//!   writes the keychain, or a 401 has the caller [`invalidate`] it by its
//!   generation, which resolves it again once: a later 401 for a
//!   generation already replaced does nothing. Set's and Clear's writes are
//!   made one at a time, in the order asked, from any window.
//! - **`github.set_token`** ("GitHub: Set Token…") asks for a token in a
//!   masked field over the window; Enter keeps the trimmed text in the
//!   keychain, Escape cancels, and the field's emptied either way.
//!   **`github.clear_token`** ("GitHub: Clear Token") deletes the keychain
//!   entry; the environment and gh are as they were.
//!
//! Under test nothing is read unless the test set a [`TokenSource`], so no
//! test reads the developer's token or runs their `gh`.

use std::{
    collections::{HashMap, VecDeque},
    ffi::OsString,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use fe_host::{ErrPipe, Pipe, ProcSpec, ProcStdio, ProcessHost};
use fe_lsp::LoginPath;
use futures::{FutureExt as _, future::Shared};
use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    Styled as _, Subscription, Task, Window, WindowId, div,
};
use kiln::{
    Cx,
    core::secrets::{Secret, SecretError, SecretStore},
    platform::command_actions::dispatch_window,
};
use kiln_l10n::{text, tr};
use kiln_shell::ModalId;

use crate::{
    Workbench,
    external_format::{Capped, Stop, run_capped},
    keychain,
    workbench::toast::{self, Toast},
};

/// The environment variables a token comes from, in the order gh reads
/// them.
pub(crate) const TOKEN_VARIABLES: [&str; 2] = ["GH_TOKEN", "GITHUB_TOKEN"];

/// The token's account in the keychain, under the app id's service: the
/// feature, then the host it's for.
pub(crate) const TOKEN_ACCOUNT: &str = "github.github.com";

/// How long `gh auth token` may take.
pub(crate) const GH_DEADLINE: Duration = Duration::from_secs(5);

/// How much `gh auth token` may write to stdout or stderr: a token is
/// well under it.
pub(crate) const GH_LIMIT: usize = 4 << 10;

/// The modal layer's id for `github.set_token`'s field.
pub(crate) const SET_TOKEN: ModalId = ModalId("github_set_token");

/// Where the token in use came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the Pull Requests panel says where it came from")
)]
pub(crate) enum TokenOrigin {
    /// The environment variable named.
    Env(&'static str),
    Keychain,
    GhCli,
}

/// A token and where it came from.
pub(crate) type Token = (TokenOrigin, Secret);

/// Where a token comes from: `env`, a snapshot of the environment, for the
/// [`TOKEN_VARIABLES`]; `store`, for the keychain entry; and `gh`, if set,
/// for gh's.
#[derive(Clone)]
pub(crate) struct TokenSource {
    pub(crate) env: Vec<(String, String)>,
    pub(crate) store: Arc<dyn SecretStore>,
    pub(crate) gh: Option<GhCli>,
}

impl Global for TokenSource {}

impl TokenSource {
    /// The app's, unless set otherwise: the process environment, the
    /// platform keychain and the `gh` on the login shell's `PATH`. Under
    /// test, nothing unless set, so no test reads the developer's token.
    pub(crate) fn of(cx: &App) -> TokenSource {
        if let Some(source) = cx.try_global::<TokenSource>() {
            return source.clone();
        }
        if cfg!(test) {
            return TokenSource {
                env: Vec::new(),
                store: Arc::new(kiln::core::secrets::MemoryStore::new()),
                gh: None,
            };
        }
        let env = (TOKEN_VARIABLES.iter())
            .filter_map(|name| Some((name.to_string(), std::env::var(name).ok()?)))
            .collect();
        TokenSource {
            env,
            store: keychain::keychain(),
            gh: Some(GhCli::local()),
        }
    }
}

/// `gh auth token`, as run to read gh's token: on `host`, looked up on and
/// run with `path`, else the host's login shell's `PATH`, within
/// `deadline`.
#[derive(Clone)]
pub(crate) struct GhCli {
    pub(crate) host: Arc<dyn ProcessHost>,
    pub(crate) path: Option<OsString>,
    pub(crate) deadline: Duration,
}

impl GhCli {
    /// This machine's, as a local window runs programs.
    fn local() -> GhCli {
        GhCli {
            host: Arc::new(fe_host::LocalProcess::with_login_shell(Arc::new(
                crate::run_process::SystemLoginShell,
            ))),
            path: None,
            deadline: GH_DEADLINE,
        }
    }

    /// The token gh prints, trimmed, blocking until it's done or its
    /// deadline: `None` for no `gh`, a failure, a timeout, too much output
    /// or nothing printed. Each is logged; what it printed never is.
    pub(crate) fn token(&self) -> Option<Secret> {
        let path = self.path.clone().or_else(|| self.host.login_path());
        let cwd = std::env::temp_dir();
        let Some(program) = LoginPath::system().resolve(Path::new("gh"), path.as_deref(), &cwd)
        else {
            log::debug!("github: no gh on the PATH, so no token from it");
            return None;
        };
        let spec = ProcSpec {
            program: program.into_os_string(),
            args: ["auth", "token", "--hostname", "github.com"]
                .map(OsString::from)
                .to_vec(),
            env: (path.into_iter())
                .map(|path| (OsString::from("PATH"), path))
                .collect(),
            cwd,
            stdio: ProcStdio {
                stdin: Pipe::Null,
                stdout: Pipe::Piped,
                stderr: ErrPipe::Piped,
            },
        };
        let deadline = Instant::now() + self.deadline;
        let io = match self.host.spawn(spec) {
            Ok(io) => io,
            Err(error) => {
                log::info!("github: couldn't run gh auth token: {error}");
                return None;
            }
        };
        match run_capped(io, None, GH_LIMIT, &Stop::default(), Some(deadline), || {}) {
            Capped::Exited {
                status: Ok(status),
                stdout,
                ..
            } if status.success() => {
                let token = String::from_utf8(stdout).ok();
                match token.as_deref().map(str::trim) {
                    Some(token) if !token.is_empty() => return Some(Secret::new(token)),
                    _ => log::info!("github: no token from gh auth token: it printed none"),
                }
            }
            Capped::Exited {
                status: Ok(status), ..
            } => log::info!("github: no token from gh auth token: it {status}"),
            Capped::Exited {
                status: Err(error), ..
            } => log::info!("github: no token from gh auth token: waiting for it failed: {error}"),
            Capped::TooMuch => {
                log::info!("github: no token from gh auth token: it printed too much")
            }
            Capped::TimedOut => log::info!(
                "github: no token from gh auth token: it took over {:?}",
                self.deadline
            ),
            Capped::Stopped => log::info!("github: no token from gh auth token: it was stopped"),
        }
        None
    }
}

/// The token `source` gives, blocking: the first of the environment's
/// [`TOKEN_VARIABLES`] set to more than blanks, the keychain's entry, then
/// gh's. A keychain that can't be read is logged and passed over.
pub(crate) fn resolve(source: &TokenSource) -> Option<Token> {
    for name in TOKEN_VARIABLES {
        let value = (source.env.iter()).find_map(|(set, value)| (set == name).then_some(value));
        if let Some(value) = value
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        {
            return Some((TokenOrigin::Env(name), Secret::new(value)));
        }
    }
    match source.store.get(&keychain::service(), TOKEN_ACCOUNT) {
        Ok(Some(secret)) if !secret.expose().trim().is_empty() => {
            return Some((TokenOrigin::Keychain, secret));
        }
        Ok(_) => {}
        Err(error) => log::warn!("github: couldn't read the token from the keychain: {error}"),
    }
    let token = source.gh.as_ref()?.token()?;
    Some((TokenOrigin::GhCli, token))
}

/// A window's token as resolved: where it came from, the secret, and its
/// generation, which a request it's refused for names to [`invalidate`] it.
#[derive(Clone, Debug)]
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the Pull Requests panel and fe-forge read it")
)]
pub(crate) struct WindowToken {
    pub(crate) origin: TokenOrigin,
    pub(crate) secret: Secret,
    pub(crate) generation: u64,
}

/// A window's token, resolved or being resolved.
type Resolving = Shared<Task<Option<WindowToken>>>;

/// A window's token, and the generation it's resolved as.
struct Entry {
    resolving: Resolving,
    generation: u64,
}

/// Each window's token, and the generation the next resolve takes.
#[derive(Default)]
struct Tokens {
    by_window: HashMap<WindowId, Entry>,
    next: u64,
}

impl Global for Tokens {}

/// Window `window`'s token: the one resolved for it, or being resolved,
/// else one resolved now on the background executor.
pub(crate) fn token(window: WindowId, cx: &mut App) -> Resolving {
    if let Some(entry) = cx.default_global::<Tokens>().by_window.get(&window) {
        return entry.resolving.clone();
    }
    start(window, cx)
}

/// Window `window`'s token of generation `refused` was refused (a 401):
/// it's resolved again, as [`token`] then gives. Only once: a refusal of a
/// generation already replaced (by this, or by Set or Clear) does nothing.
pub(crate) fn invalidate(window: WindowId, refused: u64, cx: &mut App) {
    let tokens = cx.default_global::<Tokens>();
    if (tokens.by_window.get(&window)).is_some_and(|entry| entry.generation == refused) {
        // The window's entry holds it, running, for whoever asks next.
        drop(start(window, cx));
    }
}

/// Resolves window `window`'s token on the background executor, as a new
/// generation, in place of the one it had.
fn start(window: WindowId, cx: &mut App) -> Resolving {
    let source = TokenSource::of(cx);
    let tokens = cx.default_global::<Tokens>();
    let generation = tokens.next;
    tokens.next += 1;
    let resolving = cx
        .background_spawn(async move {
            let (origin, secret) = resolve(&source)?;
            Some(WindowToken {
                origin,
                secret,
                generation,
            })
        })
        .shared();
    let entry = Entry {
        resolving: resolving.clone(),
        generation,
    };
    (cx.default_global::<Tokens>().by_window).insert(window, entry);
    resolving
}

/// The keychain changed: every window resolves its token again when next
/// asked, and [`TokenChanged`]'s observers are told.
pub(crate) fn forget_all(cx: &mut App) {
    cx.default_global::<Tokens>().by_window.clear();
    let changes = cx
        .try_global::<TokenChanged>()
        .map_or(0, |changed| changed.0);
    cx.set_global(TokenChanged(changes + 1));
}

/// How many times the keychain's token has been set or cleared
/// ([`forget_all`]): what `cx.observe_global` watches to read again with
/// the token as it is now, as the Pull Requests panel does.
pub(crate) struct TokenChanged(u64);

impl Global for TokenChanged {}

/// The commands' declarations: see [`init`].
#[allow(dead_code)]
struct GitHubCommands;

// Not offered in a remote window: gh and the keychain are this machine's.
#[kiln::command(context = "workbench && !remote")]
#[allow(dead_code)]
impl GitHubCommands {
    /// GitHub: Set Token…
    ///
    /// Asks for a GitHub token, to keep in the system keychain.
    #[command(id = "github.set_token")]
    fn set_token(&mut self, _: &mut Cx<Self>) {}

    /// GitHub: Clear Token
    ///
    /// Deletes the GitHub token kept in the system keychain.
    #[command(id = "github.clear_token")]
    fn clear_token(&mut self, _: &mut Cx<Self>) {}
}

/// Handles `github.set_token` and `github.clear_token`, and forgets a
/// window's token as it closes.
pub(crate) fn init(cx: &mut App) {
    cx.on_action(|_: &SetToken, cx| {
        let Some(handle) = dispatch_window(cx).or_else(|| cx.active_window()) else {
            return;
        };
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| {
                    if let Some(Some(workbench)) = window.root::<Workbench>() {
                        show_prompt(&workbench, window, cx);
                    }
                })
                .ok();
        });
    });
    cx.on_action(|_: &ClearToken, cx| write(None, cx));
    cx.on_window_closed(|cx, closed| {
        if cx.has_global::<Tokens>() {
            cx.global_mut::<Tokens>().by_window.remove(&closed);
        }
    })
    .detach();
}

/// Shows the masked field over `workbench`'s window.
fn show_prompt(workbench: &Entity<Workbench>, window: &mut Window, cx: &mut App) {
    let prompt = cx.new(|cx| TokenPrompt::new(window, cx));
    let layer = workbench.read(cx).shell().read(cx).modals().clone();
    layer.update(cx, |layer, cx| {
        layer.show_modal(SET_TOKEN, prompt, window, cx)
    });
}

/// The keychain writes Set and Clear asked for, made one at a time in the
/// order asked, from whichever window: they're all to the one entry.
#[derive(Default)]
struct Writes {
    waiting: VecDeque<Option<String>>,
    writing: bool,
}

impl Global for Writes {}

/// Keeps `token` in the keychain, or with `None` deletes the entry, after
/// the writes asked for before it; then every window's token is resolved
/// again, and a toast says how it went.
fn write(token: Option<String>, cx: &mut App) {
    cx.default_global::<Writes>().waiting.push_back(token);
    write_next(cx);
}

/// Starts the oldest write waiting, on the background executor, unless
/// one's under way. Each starts the next as it ends.
fn write_next(cx: &mut App) {
    let writes = cx.default_global::<Writes>();
    if writes.writing {
        return;
    }
    let Some(token) = writes.waiting.pop_front() else {
        return;
    };
    writes.writing = true;
    let (store, service) = (TokenSource::of(cx).store, keychain::service());
    let saving = token.is_some();
    let written = cx.background_spawn(async move {
        match token {
            Some(token) => store.set(&service, TOKEN_ACCOUNT, &token),
            None => store.delete(&service, TOKEN_ACCOUNT),
        }
    });
    cx.spawn(async move |cx| {
        let result = written.await;
        cx.update(|cx| {
            cx.default_global::<Writes>().writing = false;
            written_out(saving, result, cx);
            write_next(cx);
        });
    })
    .detach();
}

/// [`write`]'s end.
fn written_out(saving: bool, result: Result<(), SecretError>, cx: &mut App) {
    forget_all(cx);
    let toast = match (saving, result) {
        (true, Ok(())) => Toast::info(tr!("workbench-github-token-saved")),
        (false, Ok(())) => Toast::info(tr!("workbench-github-token-cleared")),
        (true, Err(error)) => {
            let error = error.to_string();
            Toast::error(tr!("workbench-github-token-save-failed", error = error))
        }
        (false, Err(error)) => {
            let error = error.to_string();
            Toast::error(tr!("workbench-github-token-clear-failed", error = error))
        }
    };
    toast::show(cx, toast);
}

/// `github.set_token`'s masked field, over the window.
pub(crate) struct TokenPrompt {
    field: Entity<fe_ui::TextField>,
    _submitted: Subscription,
}

impl EventEmitter<DismissEvent> for TokenPrompt {}

impl Focusable for TokenPrompt {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl kiln_shell::ModalView for TokenPrompt {
    /// Another modal took its place, or the window went inactive: nothing's
    /// kept.
    fn dismiss(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
    }
}

impl TokenPrompt {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            fe_ui::TextField::new(window, cx)
                .placeholder(text!("workbench-github-token-placeholder"))
                .name(tr!("workbench-github-token-title").to_string())
                .masked(true)
        });
        let submitted = cx.subscribe(&field, |this, field, event, cx| {
            if let fe_ui::TextFieldEvent::Submitted = event {
                let typed = field.read(cx).value().trim().to_owned();
                this.close(cx);
                if !typed.is_empty() {
                    write(Some(typed), cx);
                }
            }
        });
        Self {
            field,
            _submitted: submitted,
        }
    }

    /// Empties the field, so nothing typed is kept, and goes.
    fn close(&mut self, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.set_value("", cx));
        cx.emit(DismissEvent);
    }

    /// Escape cancels.
    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.close(cx);
            cx.stop_propagation();
        }
    }
}

impl Render for TokenPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let frame = fe_ui::PaletteFrame::new(&ui)
            .name(tr!("workbench-github-token-title"))
            .input(div().px_3().py_2().child(self.field.clone()))
            .status(tr!("workbench-github-token-note"));
        div()
            .on_key_down(cx.listener(Self::on_key_down))
            .absolute()
            .inset_0()
            .child(frame)
    }
}

#[cfg(test)]
impl TokenPrompt {
    pub(crate) fn is_masked(&self, cx: &App) -> bool {
        self.field.read(cx).is_masked()
    }

    /// What's typed in it.
    pub(crate) fn typed(&self, cx: &App) -> String {
        self.field.read(cx).value().to_owned()
    }
}
