//! The app's code plugins, a preview behind `extensions.plugins_preview`
//! (extensions record `docs/decisions/vmtnmkay62-extensions-and-plugins.md`
//! §7): WebAssembly components in the user's extensions directory, run on
//! kiln-plugin's engine with fe-plugin's `fastedit:editor` world.
//!
//! - **Gate.** The host follows the setting live. Off, no plugin is
//!   compiled, loaded or asked about, and one running unloads: its
//!   `shutdown` runs and its commands are withdrawn, while its grant record
//!   is kept. On, it's the same path as a reload.
//! - **Discovery.** A plugin is a user extension with `[contributes.plugin]`
//!   ([`set_plugin_extensions`]); a workspace's is refused. What the user
//!   granted each is in [`GRANTS_FILE`] in the state directory, decided with
//!   [`GrantStore::decide`].
//! - **Prompt.** A plugin that needs the user is a [`PendingPluginGrant`],
//!   shown once in the active window ([`PluginPrompt`]); a window activated
//!   later shows it while it's still pending. Allow records the grant,
//!   Don't Allow the decline; a prompt closed without an answer leaves it
//!   pending.
//! - **Load.** Reading, compiling and instantiating happen on the
//!   background executor, the compiled component cached under
//!   `<cache dir>/plugins`; each plugin then runs on its own thread
//!   ([`HostedPlugin`]) under kiln-plugin's [`Limits`]. Its kiln slices are
//!   live: commands on the host's [`CommandHost`], files in the trusted roots
//!   of the windows open at load (a plugin with an `fs` grant reloads when
//!   they change), secrets in the platform's secret store and the network
//!   through fe-net. Of the editor's slices, the buffers and the editor's
//!   commands are reached through [`crate::plugin_bridge`], and the
//!   decorations and status items drawn through [`crate::plugin_paint`],
//!   its diagnostics shown through [`crate::plugin_diagnostics`], and its
//!   formatters asked by Format Document through [`crate::plugin_format`];
//!   the rest answer `unimplemented` until their cards land.
//! - **Reload.** A changed manifest or component reloads the plugin, its old
//!   version shut down before the new one's `init`; with the same grants
//!   nothing is asked. An update that asks for more keeps the old version
//!   running until the user answers.
//! - **Events.** A plugin's `subscribe` sets what its [`Inbox`] takes of
//!   the editor's events ([`crate::plugin_events`]); its thread delivers
//!   them between calls, one per call, and one whose call fails stops it
//!   as a command's would.
//! - **Commands.** A plugin's commands, `<id>.<name>`, are listed in the
//!   command palette while its load runs, and a workbench runs them
//!   ([`dispatch`]) off the main thread. Unloading withdraws them.
//! - **Jobs.** A plugin with the `jobs` capability runs background jobs
//!   in worker stores of its component, shown in each window's Runs list
//!   ([`plugin_jobs`]); unloading, reloading or disabling it, or the app
//!   quitting, cancels them.
//! - **Log.** What a plugin's `log` import writes goes to the app's log and
//!   to its own ([`crate::plugin_log`]), with what the host says of it:
//!   loaded or reloaded, failed, stopped, its shutdown failed and shut
//!   down, and an answer to its prompt that couldn't be recorded.
//!
//! The extensions list reads [`plugin_states`] and calls [`unload_plugin`]
//! and [`reevaluate`]; Enter on a plugin waiting asks through the host's
//! prompt ([`grant_to_ask`], [`ask_for_grant`]). Revoking or uninstalling
//! one holds it ([`hold_plugin`]): it's unloaded, asked about no more and
//! its answers not recorded, until [`plugin_settled`] says nothing of it
//! runs or is being recorded, and [`release_plugin`] lets it go.

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    fmt, fs,
    future::poll_fn,
    io,
    io::Read as _,
    path::{Path, PathBuf},
    pin::pin,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    task::{Poll, Waker},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use fe_command::{
    Actor, CommandId, CommandMeta, ContextPredicate, DispatchError, Invocation, Source, Value,
    capability::Capability,
};
use fe_plugin::fastedit::editor::language;
use fe_plugin::navigation::UserAct;
use fe_plugin::net::FeNet;
use fe_plugin::panels::RunTicket;
use futures::{
    channel::oneshot,
    future::{self, Either},
};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Global, KeyContext, Subscription, Task, Window,
    WindowId,
};
use kiln::core::{
    ApiVersion, KeySequence,
    extension::{ExtensionSet, ExtensionSource, Manifest},
    secrets::{KeychainStore, MemoryStore, Secret, SecretError, SecretStore},
};
use kiln_l10n::{tr, verbatim};
use kiln_plugin::{
    bindings::{
        self, Level, LogSink,
        kiln::extension::events::{Event, EventKinds},
    },
    cache::ComponentCache,
    commands::{CallPlugin, CommandHost, PluginCommand},
    compat::{self, World},
    data::PluginData,
    engine::PluginEngine,
    fs::Workspace,
    grants::{
        Decision, GrantRecord, GrantStore, ProgramIdentity, Prompt, evaluate_background,
        resolve_program,
    },
    limits::{
        BackgroundLimits, Ceilings, DATA_QUOTA_CEILING, Limits, PROGRAM_DEADLINE, StoreLimiter,
    },
    manifest::{ExtensionOrigin, PluginManifest},
    runner::{Call, CallError, Diagnostic, LoadError, Reason, Reply},
    secrets::PluginSecrets,
};
use sha2::{Digest as _, Sha256};
use wasmtime::{
    Engine, Store, StoreContextMut, Trap, UpdateDeadline,
    component::{
        Component, ComponentType, HasSelf, Instance, InstancePre, Linker, Lower, ResourceTable,
        TypedFunc,
    },
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

pub use kiln_plugin::grants::GRANTS_FILE;
use kiln_plugin::grants::Version;
pub use kiln_plugin::manifest::plugin_kind;

use crate::{
    KEY_CONTEXT, PendingPluginGrant, PluginAnswer, PluginAsk, RootChanged, TrustChanged, Workbench,
    plugin_bridge::{Bridge, CallDeadline, Cancelled},
    plugin_diagnostics,
    plugin_events::{self, Inbox},
    plugin_format::{self, PluginFormatting},
    plugin_log::{self, PluginLogs},
    plugin_paint::{self, Paint},
    plugin_panel::{self, PanelEvent, QueuedEvent},
    show_plugin_prompt,
};

/// The file in the state directory each plugin's secret names are kept in.
pub const SECRETS_INDEX_FILE: &str = "plugin-secrets.toml";

/// The directory in the cache directory compiled plugins are kept in.
pub const CACHE_DIR: &str = "plugins";

/// What a plugin that doesn't link against this host's world is told, in
/// the active locale when it's shown.
pub const REBUILD: Rebuild = Rebuild;

/// [`REBUILD`]'s type: shows as `workbench-extensions-plugin-rebuild`.
#[derive(Clone, Copy, Debug)]
pub struct Rebuild;

impl fmt::Display for Rebuild {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&tr!("workbench-extensions-plugin-rebuild"))
    }
}

/// Where a plugin stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginState {
    /// Loaded, its commands registered.
    Running,
    /// Waiting for the user to grant what it asks for.
    WaitingForGrant,
    /// The user declined what it asks for: it isn't asked about again until
    /// the request changes.
    Declined,
    /// It failed, or was unloaded.
    Stopped(PluginDiagnostic),
    /// `extensions.plugins_preview` is off.
    PreviewOff,
}

/// Why a plugin stopped, for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDiagnostic {
    pub reason: StopReason,
    pub message: String,
}

impl fmt::Display for PluginDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&tr!(
            "workbench-extensions-plugin-diagnostic",
            reason = self.reason.to_string(),
            message = self.message.as_str()
        ))
    }
}

/// What stopped a plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// Its code trapped.
    Trap,
    /// A call into it ran past its deadline.
    Timeout,
    /// It failed after being refused memory.
    Memory,
    /// It broke the world's contract.
    Protocol,
    /// It couldn't be loaded: its manifest, its component or its `init`.
    Load,
    /// What it was granted couldn't be read or recorded.
    Grants,
    /// [`unload_plugin`] unloaded it.
    Unloaded,
}

impl From<Reason> for StopReason {
    fn from(reason: Reason) -> Self {
        match reason {
            Reason::Trap => Self::Trap,
            Reason::Timeout => Self::Timeout,
            Reason::Memory => Self::Memory,
            Reason::Protocol => Self::Protocol,
        }
    }
}

impl fmt::Display for StopReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&match self {
            Self::Trap => tr!("workbench-extensions-plugin-stop-trap"),
            Self::Timeout => tr!("workbench-extensions-plugin-stop-timeout"),
            Self::Memory => tr!("workbench-extensions-plugin-stop-memory"),
            Self::Protocol => tr!("workbench-extensions-plugin-stop-protocol"),
            Self::Load => tr!("workbench-extensions-plugin-stop-load"),
            Self::Grants => tr!("workbench-extensions-plugin-stop-grants"),
            Self::Unloaded => tr!("workbench-extensions-plugin-stop-unloaded"),
        })
    }
}

impl From<Diagnostic> for PluginDiagnostic {
    fn from(diagnostic: Diagnostic) -> Self {
        Self {
            reason: diagnostic.reason.into(),
            message: diagnostic.message,
        }
    }
}

/// A plugin as the extensions list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: Version,
    /// The extension's directory.
    pub dir: PathBuf,
    /// What its manifest asks for.
    pub requested: fe_command::Grants,
    /// What the user granted it.
    pub granted: fe_command::Grants,
    pub state: PluginState,
}

/// Has the host keep its grants and secrets' index in `state_dir` and its
/// compiled plugins in `cache_dir`/[`CACHE_DIR`], in place of the app's
/// directories. The plugins are decided again.
pub fn set_plugin_dirs(cx: &mut App, state_dir: PathBuf, cache_dir: PathBuf) {
    let host = host_mut(cx);
    host.dirs = Some(Dirs {
        state: state_dir,
        cache: cache_dir,
    });
    host.cache = None;
    evaluate(cx, true);
}

/// The plugins among `set`'s extensions, from the extensions service: each
/// user extension with `[contributes.plugin]`. One a workspace contributes
/// is refused, with a warning. The plugins are decided again, and those
/// running hear the config reloaded: a workspace's watcher applies its
/// extensions with no batch of changed files to tell of it.
pub fn set_plugin_extensions(cx: &mut App, set: &ExtensionSet) {
    let found = set
        .sourced()
        .filter_map(|(source, manifest)| {
            let origin = match source {
                ExtensionSource::User => ExtensionOrigin::User,
                ExtensionSource::Workspace => ExtensionOrigin::Workspace,
            };
            match PluginManifest::from_extension(manifest, origin) {
                Ok(plugin) => plugin.map(|plugin| Found::new(manifest, Ok(plugin))),
                Err(error) if origin == ExtensionOrigin::Workspace => {
                    log::warn!("{error}");
                    None
                }
                Err(error) => Some(Found::new(manifest, Err(error.to_string()))),
            }
        })
        .collect();
    set_plugins(cx, found);
    plugin_events::config_reloaded(cx);
}

/// Every plugin found, in extension order, and where it stands.
pub fn plugin_states(cx: &App) -> Vec<PluginInfo> {
    let Some(host) = cx.try_global::<PluginHost>() else {
        return Vec::new();
    };
    host.found
        .iter()
        .filter_map(|found| {
            let slot = host.slots.get(&found.id)?;
            Some(PluginInfo {
                id: found.id.clone(),
                name: found.name.clone(),
                version: found.version,
                dir: found.dir.clone(),
                requested: found
                    .plugin
                    .as_ref()
                    .map(|plugin| plugin.capabilities.clone())
                    .unwrap_or_default(),
                granted: slot.granted.clone(),
                state: slot.state.clone(),
            })
        })
        .collect()
}

/// The plugins waiting for the user's grant, in extension order.
pub fn pending_plugin_grants(cx: &App) -> Vec<PendingPluginGrant> {
    let Some(host) = cx.try_global::<PluginHost>() else {
        return Vec::new();
    };
    host.found
        .iter()
        .filter_map(|found| host.slots.get(&found.id)?.pending.clone())
        .collect()
}

/// Unloads plugin `id`: its `shutdown` runs and its commands are withdrawn,
/// and a load of it under way is cancelled. It stays stopped until
/// [`reevaluate`] or a change to it.
pub fn unload_plugin(id: &str, cx: &mut App) {
    let Some(slot) = cx
        .try_global::<PluginHost>()
        .and_then(|host| host.slots.get(id))
    else {
        return;
    };
    let identity = match &slot.want {
        Want::Load { identity, .. } => Some(identity.clone()),
        _ => slot.target().map(|(identity, _)| identity),
    };
    let diagnostic = PluginDiagnostic {
        reason: StopReason::Unloaded,
        message: tr!("workbench-extensions-plugin-unloaded", id = id).into(),
    };
    let host = cx.global_mut::<PluginHost>();
    let slot = host.slots.get_mut(id).expect("found above");
    slot.stopped = identity.map(|identity| (identity, diagnostic.clone()));
    slot.set_want(Want::Unload(PluginState::Stopped(diagnostic)));
    drive(id, cx);
}

/// Holds plugin `id` to revoke or uninstall it: it unloads as
/// [`unload_plugin`] does, its request is no longer pending and a prompt
/// showing it decides nothing, and until [`release_plugin`] it isn't loaded
/// or asked about, nor an answer to it recorded; an evaluation that started
/// before the release decides nothing of it. `None` if it's held already:
/// one operation at a time.
pub(crate) fn hold_plugin(id: &str, cx: &mut App) -> Option<HoldToken> {
    static TOKENS: AtomicU64 = AtomicU64::new(0);
    let host = host_mut(cx);
    if host.held.contains_key(id) {
        return None;
    }
    let token = TOKENS.fetch_add(1, Ordering::Relaxed);
    let stopped = (host.slots.get(id)).and_then(|slot| slot.stopped.clone());
    host.held.insert(id.to_owned(), Hold { token, stopped });
    *host.generations.entry(id.to_owned()).or_default() += 1;
    // One not decided yet has a slot now, so it shows stopped.
    let slot = host.slots.entry(id.to_owned()).or_insert_with(Slot::new);
    slot.pending = None;
    invalidate_prompts(cx);
    unload_plugin(id, cx);
    cx.refresh_windows();
    Some(HoldToken(token))
}

/// A hold on a plugin, which only [`release_plugin`] lets go.
#[must_use]
pub(crate) struct HoldToken(u64);

/// What a released plugin comes back as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Release {
    /// Its grants were forgotten: none shows, and it stays stopped until
    /// it's decided again.
    Forgotten,
    /// The operation failed: it's as it was before the hold, running again
    /// if it ran, stopped if it was.
    Restored,
}

/// A plugin held, and whether it was stopped before.
struct Hold {
    token: u64,
    stopped: Option<(Identity, PluginDiagnostic)>,
}

/// Whether nothing of plugin `id` runs, loads, unloads or has an answer
/// being recorded.
pub(crate) fn plugin_settled(id: &str, cx: &App) -> bool {
    let Some(host) = cx.try_global::<PluginHost>() else {
        return true;
    };
    let idle = (host.slots.get(id))
        .is_none_or(|slot| !slot.busy && slot.loaded.is_none() && slot.loading.is_none());
    idle && !host.answering.contains(id)
}

/// Lets plugin `id` go after the [`hold_plugin`] that gave `token`, as
/// `release` says. Restored, only it is decided again.
pub(crate) fn release_plugin(id: &str, token: HoldToken, release: Release, cx: &mut App) {
    let host = host_mut(cx);
    let ours = (host.held.get(id)).is_some_and(|hold| hold.token == token.0);
    if !ours {
        return;
    }
    let hold = host.held.remove(id).expect("held");
    *host.generations.entry(id.to_owned()).or_default() += 1;
    if let Some(slot) = host.slots.get_mut(id) {
        match release {
            Release::Forgotten => slot.granted = fe_command::Grants::new(),
            Release::Restored => slot.stopped = hold.stopped,
        }
    }
    if release == Release::Restored {
        // Not forced: what else stopped stays stopped.
        evaluate(cx, false);
    }
    cx.refresh_windows();
}

/// Whether the plugins run: the host's preview, else the settings'.
pub(crate) fn preview_on(cx: &App) -> bool {
    match cx.try_global::<PluginHost>() {
        Some(host) => host.preview,
        None => cx
            .try_global::<kiln::GlobalSettings<fe_config::Settings>>()
            .is_some_and(|global| global.settings().extensions.plugins_preview),
    }
}

/// Decides every plugin again from its manifest, its component and its
/// grants, restarting those that stopped.
pub fn reevaluate(cx: &mut App) {
    evaluate(cx, true);
}

/// Runs `run`'s command if a running plugin registered it, off the main
/// thread, and returns true; false otherwise. One that doesn't apply in
/// `run`'s context, or whose args don't fit, is refused, as the command
/// registry refuses one. A call that unloads the plugin stops it, with its
/// diagnostic.
pub(crate) fn dispatch(run: &fe_gpui::commands::RunCommand, cx: &mut App) -> bool {
    dispatch_sharing(run, None, cx)
}

/// [`dispatch`], of a command run by a user's act that also reaches the
/// plugin another way (a panel button's press, as `activated`): both calls
/// share `shared`, which opens one place between them.
pub(crate) fn dispatch_sharing(
    run: &fe_gpui::commands::RunCommand,
    shared: Option<UserAct>,
    cx: &mut App,
) -> bool {
    let Some(host) = cx.try_global::<PluginHost>() else {
        return false;
    };
    let found = host.slots.iter().find_map(|(id, slot)| {
        let loaded = slot.loaded.as_ref()?;
        let command = loaded
            .commands
            .iter()
            .find(|command| *command.id() == run.0.command)?;
        Some((
            id.clone(),
            loaded.load,
            command.clone(),
            loaded.plugin.clone(),
        ))
    });
    let Some((id, load, command, plugin)) = found else {
        return false;
    };
    if let Err(error) = check_invocation(command.meta(), &run.0) {
        log::warn!("{error}");
        return true;
    }
    let args = run.0.args.clone();
    // The user ran it: its call may reveal one of the plugin's panels, in
    // the window it was run in, once it's over. The arguments as the
    // plugin is handed them (`PluginCommand::run`).
    let handed = match args.is_null() {
        true => "{}".to_owned(),
        false => args.to_string(),
    };
    let ticket = plugin_panel::views().user_run(&id, command.id().as_str(), &handed);
    // And, if it is a user's act, open one place (`navigation.open`).
    let act = users_act(&run.0, &id).then(|| shared.unwrap_or_default());
    let window = kiln::platform::command_actions::dispatch_window(cx).or(cx.active_window());
    let this_run = ThisRun {
        ticket: ticket.ticket(),
        act,
    };
    let ran = cx.background_spawn(async move {
        let ran = UserRunGuard::during(this_run, || command.run(&args));
        let stopped = match lock(&plugin).state() {
            kiln_plugin::runner::PluginState::Unloaded(diagnostic) => Some(diagnostic.clone()),
            kiln_plugin::runner::PluginState::Running => None,
        };
        (ran, stopped)
    });
    cx.spawn(async move |cx| {
        let (ran, stopped) = ran.await;
        let reveal = plugin_panel::views().end_user_run(ticket);
        if let Err(error) = ran {
            log::warn!("{error}");
        }
        if let Some(diagnostic) = stopped {
            cx.update(|cx| stopped_running(&id, load, diagnostic, cx));
        } else if let Some(panel) = reveal {
            // Not a later load's panel, if the plugin was reloaded meanwhile.
            cx.update(|cx| {
                if is_current_load(&id, load, cx) {
                    _ = plugin_panel::reveal(&id, &panel, window, cx);
                }
            });
        }
    })
    .detach();
    true
}

/// Whether running `invocation`, of one of plugin `plugin`'s commands, is a
/// user's act: the user ran it, or clicked the plugin's own status item,
/// which runs as the plugin, from the mouse.
fn users_act(invocation: &Invocation, plugin: &str) -> bool {
    match &invocation.actor {
        Actor::User => true,
        Actor::Host(actor) => actor == plugin && invocation.source == Source::Mouse,
        Actor::Ai { .. } | Actor::Lsp | Actor::Format => false,
    }
}

/// A run of a plugin's command that [`dispatch`] makes.
pub(crate) struct ThisRun {
    /// Its `panels.reveal` ticket.
    ticket: RunTicket,
    /// The user's act it delivers, if it is one ([`users_act`]).
    act: Option<UserAct>,
}

// The run of a plugin command this thread is making (`dispatch`), for
// `HostedPlugin::call` to hand the plugin's thread with that run's
// `run-command` call: kiln's `PluginCommand::run` makes the call, and has
// no room for it.
thread_local! {
    static USER_RUN: Cell<Option<ThisRun>> = const { Cell::new(None) };
}

/// [`USER_RUN`] while a run is being made.
struct UserRunGuard;

impl UserRunGuard {
    /// Runs `run` with `this` as this thread's run: the first `run-command`
    /// call it makes takes it, and nothing after it.
    fn during<R>(this: ThisRun, run: impl FnOnce() -> R) -> R {
        USER_RUN.set(Some(this));
        let _cleared = UserRunGuard;
        run()
    }

    /// The run this thread is making, if it is making one and no call took
    /// it yet.
    fn take() -> Option<ThisRun> {
        USER_RUN.take()
    }
}

impl Drop for UserRunGuard {
    fn drop(&mut self) {
        USER_RUN.set(None);
    }
}

/// The host plugins' commands are registered on and authorized against,
/// once a plugin has loaded.
pub(crate) fn command_host(cx: &App) -> Option<CommandHost> {
    cx.try_global::<PluginHost>()?.commands.clone()
}

/// Whether `invocation` may run `meta`'s command, as the command registry
/// checks one before running it: it applies in the invocation's context,
/// and its args fit. A command without an args schema takes none; one with
/// takes a table (or nothing, read as an empty table) holding no null and
/// every key the schema's `required` names.
fn check_invocation(meta: &CommandMeta, invocation: &Invocation) -> Result<(), DispatchError> {
    let command = meta.id.clone();
    if let Some(predicate) = &meta.context
        && !predicate.eval(&invocation.context)
    {
        let predicate = predicate.clone();
        return Err(DispatchError::NotInContext { command, predicate });
    }
    let bad = |message: String| Err(DispatchError::BadArgs { command, message });
    let empty = serde_json::Map::new();
    let table = match &invocation.args {
        Value::Null => &empty,
        Value::Object(table) => table,
        _ if meta.args_schema.is_none() => {
            return bad(tr!("workbench-extensions-plugin-args-none").into());
        }
        _ => return bad(tr!("workbench-extensions-plugin-args-table").into()),
    };
    let Some(schema) = &meta.args_schema else {
        return if table.is_empty() {
            Ok(())
        } else {
            bad(tr!("workbench-extensions-plugin-args-none").into())
        };
    };
    if table.values().any(has_null) {
        return bad(tr!("workbench-extensions-plugin-args-null").into());
    }
    let required = schema.get("required").and_then(Value::as_array);
    let missing = required
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|key| !table.contains_key(*key));
    match missing {
        Some(key) => bad(tr!("workbench-extensions-plugin-args-missing", key = key).into()),
        None => Ok(()),
    }
}

fn has_null(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.iter().any(has_null),
        Value::Object(table) => table.values().any(has_null),
        _ => false,
    }
}

/// The workbench's key context with a flag for each load whose commands are
/// listed, so the palette lists them; none while no plugin has commands.
pub(crate) fn key_context(cx: &App) -> Option<KeyContext> {
    let host = cx.try_global::<PluginHost>()?;
    let mut flags = host
        .slots
        .values()
        .filter_map(|slot| slot.loaded.as_ref())
        .filter(|loaded| !loaded.commands.is_empty())
        .map(|loaded| loaded.flag())
        .peekable();
    flags.peek()?;
    let mut context = KeyContext::default();
    context.add(KEY_CONTEXT);
    flags.for_each(|flag| context.add(flag));
    Some(context)
}

/// A command a loaded plugin registered, as the Keyboard Shortcuts editor
/// and Search Keymaps list it (T2107).
pub(crate) struct PluginCommandRow {
    /// Its id, title and the context the plugin declared it for - not the
    /// palette's copy, whose context carries the load's flag as well.
    pub(crate) meta: CommandMeta,
    /// The plugin's display name, which the Source column shows: a user
    /// knows a plugin by its name, not by the id its commands are under.
    pub(crate) plugin: String,
}

/// Every loaded plugin's commands, each with the plugin it belongs to.
///
/// One definition with two readers, so a command cannot be titled one way
/// in the Keyboard Shortcuts editor and another in Search Keymaps. The
/// commands a plugin registered but bound to nothing are here too: a row
/// without a binding is where Add Keybinding starts.
pub(crate) fn plugin_commands(cx: &App) -> Vec<PluginCommandRow> {
    let Some(host) = cx.try_global::<PluginHost>() else {
        return Vec::new();
    };
    (host.slots.values())
        .filter_map(|slot| slot.loaded.as_ref())
        .flat_map(|loaded| {
            let plugin = loaded.artifact.manifest.name.clone();
            (loaded.commands.iter()).map(move |command| PluginCommandRow {
                meta: command.meta().clone(),
                plugin: plugin.clone(),
            })
        })
        .collect()
}

/// The trusted roots of the open windows changed, maybe: those of plugins
/// with an `fs` grant reload if so.
pub(crate) fn workspace_changed(cx: &mut App) {
    if !cx.has_global::<PluginHost>() {
        return;
    }
    let open = open_roots(cx);
    if cx.has_global::<PluginHost>() {
        *cx.global::<PluginHost>()
            .open_roots
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = open;
    }
    let roots = trusted_roots(cx);
    set_workspace_roots(cx, roots);
}

/// Has plugins reach `roots` as the workspace: a load under way for other
/// roots is cancelled at once, before its `init`, and the plugins with an
/// `fs` grant reload on them.
pub(crate) fn set_workspace_roots(cx: &mut App, roots: Vec<PathBuf>) {
    let host = host_mut(cx);
    if host.workspace == roots {
        return;
    }
    host.workspace = roots.clone();
    host.jobs.set_roots(roots.clone());
    // What reaches files is wanted on the new roots now, not once decided
    // again: a load on the old ones is cancelled, and none starts.
    for slot in host.slots.values_mut() {
        let Want::Load { identity, artifact } = &slot.want else {
            continue;
        };
        if identity.workspace.is_some() && identity.workspace.as_ref() != Some(&roots) {
            let identity = Identity {
                workspace: Some(roots.clone()),
                ..identity.clone()
            };
            let artifact = artifact.clone();
            slot.set_want(Want::Load { identity, artifact });
        }
    }
    if let Some(commands) = &host.commands {
        commands.set_workspace(Workspace { roots });
    }
    drive_all(cx);
    evaluate(cx, false);
}

/// [`drive`]s every plugin.
fn drive_all(cx: &mut App) {
    let ids: Vec<String> = cx.global::<PluginHost>().slots.keys().cloned().collect();
    for id in ids {
        drive(&id, cx);
    }
}

/// Turns the preview on or off, as the settings do. Off, at once, plugins
/// unload, loads under way are cancelled and prompts showing decide
/// nothing.
pub(crate) fn set_preview(cx: &mut App, on: bool) {
    let host = host_mut(cx);
    if host.preview == on {
        return;
    }
    host.preview = on;
    if !on {
        for slot in host.slots.values_mut() {
            slot.pending = None;
            slot.set_want(Want::Unload(PluginState::PreviewOff));
        }
        cx.default_global::<Asking>().prompts.clear();
        drive_all(cx);
    }
    evaluate(cx, on);
}

/// A plugin found in the extensions: its manifest's plugin entry, or why it
/// has none.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    id: String,
    name: String,
    version: Version,
    license: String,
    dir: PathBuf,
    /// The API version its manifest's `engine` names, whose world it runs
    /// against.
    engine: ApiVersion,
    plugin: Result<PluginManifest, String>,
    /// The language servers its extension contributes, `[contributes.lsp.<name>]`.
    lsp_servers: Vec<String>,
}

impl Found {
    pub(crate) fn new(manifest: &Manifest, plugin: Result<PluginManifest, String>) -> Self {
        Self {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version,
            license: manifest.license.expr.clone(),
            dir: manifest.dir.clone(),
            engine: manifest.engine,
            plugin,
            lsp_servers: (manifest.app.get("lsp").and_then(toml::Value::as_table))
                .map(|table| table.keys().cloned().collect())
                .unwrap_or_default(),
        }
    }
}

/// Hands the host the plugins found, and decides them again. One no longer
/// found unloads at once, a load of it under way cancelled; one whose
/// manifest changed has no request pending until it's decided again.
pub(crate) fn set_plugins(cx: &mut App, found: Vec<Found>) {
    *lock(own_server_map()) = (found.iter())
        .map(|found| {
            let declared = (found.dir.clone(), found.lsp_servers.clone());
            (found.id.clone(), declared)
        })
        .collect();
    let host = host_mut(cx);
    for (id, slot) in &mut host.slots {
        let now = found.iter().find(|found| found.id == *id);
        let before = host.found.iter().find(|found| found.id == *id);
        match now {
            None => {
                slot.gone = true;
                slot.pending = None;
                slot.set_want(Want::Unload(PluginState::PreviewOff));
            }
            // Its request is decided again: what it asked before isn't
            // pending meanwhile.
            Some(now) if Some(now) != before => slot.pending = None,
            Some(_) => {}
        }
    }
    host.found = found;
    invalidate_prompts(cx);
    drive_all(cx);
    evaluate(cx, false);
}

/// The limits a plugin loads under: `base` for what the user waits on, its
/// manifest's background limits, each over-ridden by the user's own
/// `[extensions.plugin_limits]` for it, which win and need no prompt, then
/// held to what this computer allows. A setting is a user's choice, so
/// past a ceiling it is lowered to it, as a manifest's is.
fn effective_limits(
    base: Limits,
    manifest: &BackgroundLimits,
    user: Option<&fe_config::settings::PluginLimitsSettings>,
    ceilings: &Ceilings,
) -> (Limits, BackgroundLimits) {
    let mut limits = base;
    let mut background = *manifest;
    if let Some(user) = user {
        if let Some(ms) = user.call_deadline_ms {
            let range = fe_config::settings::PLUGIN_CALL_DEADLINE_MS;
            limits.call_deadline = Duration::from_millis(ms.clamp(*range.start(), *range.end()));
        }
        if let Some(bytes) = user.memory_bytes() {
            let bytes = bytes.min(fe_config::settings::PLUGIN_MEMORY_MAX);
            limits.memory_bytes = usize::try_from(bytes).unwrap_or(limits.memory_bytes);
        }
        if let Some(bytes) = user.background_memory_bytes() {
            background.memory_bytes = bytes;
        }
        if let Some(secs) = user.background_wall_secs() {
            background.wall = Duration::from_secs(secs);
        }
        if let Some(bytes) = user.background_data_bytes() {
            background.data_bytes = Some(bytes);
        }
    }
    let (mut background, _) = ceilings.clamp(background);
    // The data quota's ceiling is the same on every computer.
    background.data_bytes = background
        .data_bytes
        .map(|bytes| bytes.min(DATA_QUOTA_CEILING));
    (limits, background)
}

/// The host's directories.
#[derive(Clone, Debug)]
struct Dirs {
    state: PathBuf,
    cache: PathBuf,
}

/// The app's plugins and what runs them.
pub(crate) struct PluginHost {
    dirs: Option<Dirs>,
    cache: Option<Arc<ComponentCache>>,
    secrets: Arc<dyn SecretStore>,
    preview: bool,
    found: Vec<Found>,
    slots: HashMap<String, Slot>,
    /// Made with the first load, once the app's commands are registered.
    commands: Option<CommandHost>,
    /// The plugins' way to the buffers and the editor's commands, made
    /// with `commands`.
    bridge: Option<Bridge>,
    /// What each plugin runs under.
    pub(crate) limits: Limits,
    /// Each plugin's own log.
    logs: PluginLogs,
    /// The trusted roots of the open windows.
    workspace: Vec<PathBuf>,
    /// Every open root and its trust, for `settings.get`.
    open_roots: OpenRoots,
    /// The plugin settings problems published in [`ConfigDiagnostics`] now,
    /// so that a load or an unload replaces its own and leaves the config
    /// service's alone (T2094).
    settings_problems: Vec<fe_config::Diagnostic>,
    /// The plugins' background jobs: their queue and their runs.
    pub(crate) jobs: plugin_jobs::JobsHub,
    evaluating: Option<Task<()>>,
    /// The palette entries listed so far, by load: each is listed once.
    listed: HashSet<u64>,
    /// The plugins whose answer is being recorded: an evaluation that
    /// started before doesn't make them pending again.
    answering: HashSet<String>,
    /// The plugins held for revoking or uninstalling: none is loaded, asked
    /// about or has an answer recorded.
    held: HashMap<String, Hold>,
    /// Each plugin's generation, which a hold and its release move on: an
    /// evaluation that started in another decides nothing of it.
    generations: HashMap<String, u64>,
    /// What the plugins did, for the tests.
    #[cfg(test)]
    pub(crate) record: Arc<Mutex<Vec<String>>>,
    /// Under test, each load waits for a message here before it starts.
    #[cfg(test)]
    pub(crate) load_gate: Option<async_channel::Receiver<()>>,
    /// Under test, each evaluation waits for a message here once it has
    /// decided, before it applies that.
    #[cfg(test)]
    pub(crate) evaluation_gate: Option<async_channel::Receiver<()>>,
}

impl Global for PluginHost {}

/// One plugin.
struct Slot {
    granted: fe_command::Grants,
    state: PluginState,
    pending: Option<PendingPluginGrant>,
    loaded: Option<Loaded>,
    /// What the last evaluation decided, done once no load or unload is
    /// under way.
    want: Want,
    /// Whether a load or an unload is under way.
    busy: bool,
    /// The load under way.
    loading: Option<Loading>,
    /// What stopped, and why, which isn't loaded again until it changes or
    /// [`reevaluate`] is called: the slot shows why while it's wanted.
    stopped: Option<(Identity, PluginDiagnostic)>,
    /// Whether it's no longer found: it's dropped once unloaded.
    gone: bool,
}

impl Slot {
    fn new() -> Self {
        Self {
            granted: fe_command::Grants::new(),
            state: PluginState::PreviewOff,
            pending: None,
            loaded: None,
            want: Want::Keep,
            busy: false,
            loading: None,
            stopped: None,
            gone: false,
        }
    }

    /// Sets what the slot should have, cancelling a load under way that it
    /// no longer wants.
    fn set_want(&mut self, want: Want) {
        let wanted = match &want {
            Want::Load { identity, .. } => self
                .loading
                .as_ref()
                .is_some_and(|loading| loading.identity == *identity),
            Want::Keep => true,
            Want::Unload(_) => false,
        };
        if !wanted {
            self.cancel_load();
        }
        self.want = want;
    }

    fn cancel_load(&self) {
        if let Some(loading) = &self.loading {
            loading.cancel.store(true, Ordering::Release);
        }
    }

    /// What the slot runs, or is loading and hasn't cancelled: the load
    /// under way first, as the newer.
    fn target(&self) -> Option<(Identity, Arc<Artifact>)> {
        let loading = self
            .loading
            .as_ref()
            .filter(|loading| !loading.cancel.load(Ordering::Acquire))
            .map(|loading| (loading.identity.clone(), loading.artifact.clone()));
        loading.or_else(|| {
            let loaded = self.loaded.as_ref()?;
            Some((loaded.identity.clone(), loaded.artifact.clone()))
        })
    }
}

/// A load under way, and what cancels it: set, the load stops before
/// compiling, before instantiating and before `init`.
struct Loading {
    identity: Identity,
    artifact: Arc<Artifact>,
    cancel: Arc<AtomicBool>,
}

/// What a load ran: its component, the world it runs against, grants, the
/// programs its spawn grants are bound to and those suspended, and, with an
/// `fs` grant, roots.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    sha256: [u8; 32],
    world: World,
    version: Version,
    grants: fe_command::Grants,
    programs: BTreeMap<String, ProgramIdentity>,
    suspended: Vec<String>,
    workspace: Option<Vec<PathBuf>>,
}

/// What a load is made from: the plugin's manifest, its component and its
/// grant record, whose spawn grants it runs with.
struct Artifact {
    manifest: PluginManifest,
    bytes: Vec<u8>,
    record: GrantRecord,
}

/// What a slot should have.
enum Want {
    /// This load running.
    Load {
        identity: Identity,
        artifact: Arc<Artifact>,
    },
    /// What runs, if anything, kept as it is: while an update that asks for
    /// more waits, or was declined.
    Keep,
    /// Nothing running, in this state.
    Unload(PluginState),
}

/// A plugin running.
struct Loaded {
    /// Which load of the session it is.
    load: u64,
    identity: Identity,
    /// What it was loaded from, to load it again on other roots.
    artifact: Arc<Artifact>,
    plugin: Arc<Mutex<HostedPlugin>>,
    commands: Vec<PluginCommand>,
    /// Its events.
    inbox: Inbox,
    /// Its background jobs, with the `jobs` capability.
    jobs: Option<plugin_jobs::JobsLoad>,
}

impl Loaded {
    /// The key-context flag its palette entries need.
    fn flag(&self) -> String {
        format!("plugin_load_{}", self.load)
    }
}

/// The host, made on first use, following the settings' preview.
/// A plugin's contributed schema as fe-config checks it: a JSON schema of
/// its keys, and the keys no settings file (and no project file) may set,
/// each with the warning fe-config positions at the key.
///
/// `check_schema` checks a value's `type`, so a key of the wrong type is a
/// positioned error. It does not check `enum` membership or an array's item
/// types: those two stay with `SettingsSchema::resolve`, which drops the
/// value and reports it in the plugin's log, as before.
fn plugin_settings_schema(
    id: &str,
    schema: &kiln_plugin::settings::SettingsSchema,
) -> fe_config::PluginSettingsSchema {
    use kiln_plugin::settings::{Kind, Scope};

    fn json_type(kind: &Kind) -> serde_json::Value {
        match kind {
            Kind::String | Kind::Enum(_) => serde_json::json!({ "type": "string" }),
            Kind::Number => serde_json::json!({ "type": "number" }),
            Kind::Integer => serde_json::json!({ "type": "integer" }),
            Kind::Boolean => serde_json::json!({ "type": "boolean" }),
            Kind::Array(item) => serde_json::json!({
                "type": "array",
                "items": json_type(item),
            }),
        }
    }

    let properties: serde_json::Map<String, serde_json::Value> = schema
        .keys
        .iter()
        .map(|(name, key)| (name.clone(), json_type(&key.kind)))
        .collect();
    let secret_keys = schema
        .keys
        .iter()
        .filter(|(_, key)| key.secret)
        .map(|(name, _)| {
            (
                name.clone(),
                tr!("kiln-plugin-settings-secret-in-file", key = name.as_str()).to_string(),
            )
        })
        .collect();
    let user_only_keys = schema
        .keys
        .iter()
        .filter(|(_, key)| !key.secret && key.scope != Scope::Project)
        .map(|(name, _)| {
            (
                name.clone(),
                tr!("kiln-plugin-settings-not-project", key = name.as_str()).to_string(),
            )
        })
        .collect();
    fe_config::PluginSettingsSchema {
        id: id.to_owned(),
        schema: Arc::new(serde_json::json!({
            "type": "object",
            "properties": properties,
        })),
        secret_keys,
        user_only_keys,
    }
}

/// Hands the loaded plugins' settings schemas to fe-config and publishes
/// their settings problems, in place of the ones published before.
///
/// A plugin loading or unloading changes these problems with no settings
/// file changed, so the config service has no batch to re-read on: the host
/// checks the files itself and puts the result in [`ConfigDiagnostics`], as
/// kiln's extension source does for a contributed file between batches. The
/// schemas stay with fe-config too, so the service's own next read of the
/// files reports the same problems.
fn republish_plugin_settings(cx: &mut App) {
    let host = cx.global::<PluginHost>();
    let schemas: Vec<fe_config::PluginSettingsSchema> = host
        .slots
        .iter()
        .filter_map(|(id, slot)| {
            let loaded = slot.loaded.as_ref()?;
            let schema = loaded.artifact.manifest.settings.as_ref()?;
            Some(plugin_settings_schema(id, schema))
        })
        .collect();
    let roots = host.workspace.clone();
    let previous = host.settings_problems.clone();
    fe_config::set_plugin_schemas(schemas.clone());

    let user = fe_config::paths::user_settings_path();
    let mut problems = fe_config::plugin_settings_problems(user, None, schemas.clone());
    // Each open root's project file is a layer of its own: its keys are
    // narrowed as a project file's are, and the user's file is not read
    // again for it.
    for root in roots {
        let project = fe_config::paths::project_settings_path(&root);
        problems.extend(fe_config::plugin_settings_problems(
            None,
            Some(project),
            schemas.clone(),
        ));
    }
    if previous == problems {
        return;
    }
    cx.global_mut::<PluginHost>().settings_problems = problems.clone();
    let mut all = cx
        .try_global::<kiln::platform::config::ConfigDiagnostics>()
        .map(|all| all.0.clone())
        .unwrap_or_default();
    all.retain(|diagnostic| !previous.contains(diagnostic));
    all.extend(problems);
    cx.set_global(kiln::platform::config::ConfigDiagnostics(all));
}

fn host_mut(cx: &mut App) -> &mut PluginHost {
    if !cx.has_global::<PluginHost>() {
        let preview = cx
            .try_global::<kiln::GlobalSettings<fe_config::Settings>>()
            .is_some_and(|global| global.settings().extensions.plugins_preview);
        let logs = plugin_log::logs(cx);
        cx.set_global(PluginHost {
            dirs: default_dirs(),
            cache: None,
            secrets: secret_store(),
            preview,
            found: Vec::new(),
            slots: HashMap::new(),
            commands: None,
            bridge: None,
            limits: Limits::default(),
            logs,
            workspace: Vec::new(),
            open_roots: OpenRoots::default(),
            settings_problems: Vec::new(),
            jobs: plugin_jobs::JobsHub::default(),
            evaluating: None,
            listed: HashSet::new(),
            answering: HashSet::new(),
            held: HashMap::new(),
            generations: HashMap::new(),
            #[cfg(test)]
            record: Arc::default(),
            #[cfg(test)]
            load_gate: None,
            #[cfg(test)]
            evaluation_gate: None,
        });
        cx.observe_global::<kiln::GlobalSettings<fe_config::Settings>>(|cx| {
            let on = cx
                .global::<kiln::GlobalSettings<fe_config::Settings>>()
                .settings()
                .extensions
                .plugins_preview;
            set_preview(cx, on);
        })
        .detach();
        // Each batch of config files reloaded, whatever it changed: the
        // settings, an extension, its themes, keymaps or menus.
        cx.observe_global::<kiln::platform::config::ChangedFiles>(plugin_events::config_reloaded)
            .detach();
        // Quitting cancels every plugin's jobs.
        cx.on_app_quit(plugin_jobs::quit).detach();
        // The Runs lists follow the jobs, from the first one started.
        let hub = cx.global::<PluginHost>().jobs.clone();
        plugin_jobs::serve(&hub, cx);
        // A closed window's buffers may be open nowhere else now, whoever
        // still holds its workbench.
        cx.on_window_closed(|cx, _| {
            cx.defer(plugin_events::sync);
            cx.defer(plugin_paint::sync);
        })
        .detach();
    }
    cx.global_mut::<PluginHost>()
}

/// Plugin `id`'s name, as its manifest gives it, if it's found.
pub(crate) fn plugin_name(id: &str, cx: &App) -> Option<String> {
    let host = cx.try_global::<PluginHost>()?;
    let found = host.found.iter().find(|found| found.id == id)?;
    Some(found.name.clone())
}

/// The app's state and cache directories; none under test, where each sets
/// its own.
fn default_dirs() -> Option<Dirs> {
    if cfg!(test) {
        return None;
    }
    let paths = fe_config::paths::app_paths();
    Some(Dirs {
        state: paths.state_dir()?.to_owned(),
        cache: paths.cache_dir()?.to_owned(),
    })
}

/// The platform keychain, opened on first use; under test, memory.
fn secret_store() -> Arc<dyn SecretStore> {
    if cfg!(test) {
        return Arc::new(MemoryStore::new());
    }
    static KEYCHAIN: OnceLock<Arc<Keychain>> = OnceLock::new();
    KEYCHAIN
        .get_or_init(|| Arc::new(Keychain::default()))
        .clone()
}

/// The keychain, opened on its first use, on the plugin's thread: opening it
/// connects to the Secret Service on Linux. One that fails to open is
/// opened again next time.
#[derive(Default)]
struct Keychain(OnceLock<KeychainStore>);

impl Keychain {
    fn store(&self) -> Result<&KeychainStore, SecretError> {
        if let Some(store) = self.0.get() {
            return Ok(store);
        }
        let store = KeychainStore::new()?;
        Ok(self.0.get_or_init(|| store))
    }
}

impl SecretStore for Keychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, SecretError> {
        self.store()?.get(service, account)
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
        self.store()?.set(service, account, secret)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
        self.store()?.delete(service, account)
    }
}

/// Every root open in a window now, with whether it is trusted: what a plugin's `settings.get`
/// is answered from, so an open but untrusted root gets no project keys instead of "not open".
type OpenRoots = Arc<Mutex<Vec<(PathBuf, bool)>>>;

/// Every root open in a window now, with whether plugins may reach it: only a trusted local
/// one. A remote window's root is a host's path, which a plugin, running here, would read on
/// this machine instead, so it's open but never trusted to plugins, whatever its trust
/// (docs/decisions/j8wvgszah0-remote-development.md § 9).
pub(crate) fn open_roots(cx: &App) -> Vec<(PathBuf, bool)> {
    let mut roots: Vec<(PathBuf, bool)> = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<Workbench>())
        .filter_map(|window| window.read(cx).ok())
        .filter_map(|workbench| {
            let trusted = workbench.root_trusted() && !workbench.is_remote(cx);
            Some((workbench.root()?.to_owned(), trusted))
        })
        .collect();
    roots.sort();
    roots.dedup();
    roots
}

/// The trusted roots of the local windows open now: a remote window's root is never a plugin's
/// ([`open_roots`]).
fn trusted_roots(cx: &App) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<Workbench>())
        .filter_map(|window| window.read(cx).ok())
        .filter(|workbench| workbench.root_trusted() && !workbench.is_remote(cx))
        .filter_map(|workbench| workbench.root().map(Path::to_owned))
        .collect();
    roots.sort();
    roots.dedup();
    roots
}

/// What deciding a plugin found.
enum Outcome {
    /// The preview is off.
    Off,
    /// It can't load, as `reason` says.
    Failed(StopReason, String),
    /// Load it against `world`, with these grants, and the record they're
    /// from.
    Load {
        world: World,
        grants: fe_command::Grants,
        sha256: [u8; 32],
        bytes: Vec<u8>,
        record: Box<GrantRecord>,
    },
    /// Ask about it, with what each program it wants resolves to.
    Ask(PluginAsk, Vec<ProgramIdentity>),
    Declined,
}

/// Decides each plugin again off the main thread, then does what that
/// decided. `force` restarts those that stopped.
fn evaluate(cx: &mut App, force: bool) {
    let host = host_mut(cx);
    if force {
        host.slots.values_mut().for_each(|slot| slot.stopped = None);
    }
    let preview = host.preview;
    let found = host.found.clone();
    let store = host
        .dirs
        .as_ref()
        .map(|dirs| GrantStore::new(dirs.state.join(GRANTS_FILE)));
    let generations = host.generations.clone();
    #[cfg(test)]
    let gate = host.evaluation_gate.clone();
    let task = cx.spawn(async move |cx| {
        let outcomes = cx
            .background_spawn(async move { decide(preview, &found, store.as_ref()) })
            .await;
        #[cfg(test)]
        if let Some(gate) = gate {
            gate.recv().await.ok();
        }
        cx.update(|cx| apply(outcomes, &generations, cx));
    });
    cx.global_mut::<PluginHost>().evaluating = Some(task);
}

/// What each of `found` comes to, with what it was granted: blocking.
fn decide(
    preview: bool,
    found: &[Found],
    store: Option<&GrantStore>,
) -> Vec<(String, fe_command::Grants, Outcome)> {
    let path_var = search_path(std::env::var_os("PATH"));
    let record = |id: &str| {
        let record = store.map(|store| store.get(id));
        match record {
            Some(Ok(Some(record))) => record,
            Some(Err(error)) => {
                log::warn!("can't read plugin {id}'s grants: {error}");
                GrantRecord::default()
            }
            _ => GrantRecord::default(),
        }
    };
    found
        .iter()
        .map(|found| {
            let id = found.id.clone();
            let plugin = match &found.plugin {
                Ok(plugin) => plugin,
                Err(error) => {
                    let outcome = Outcome::Failed(StopReason::Load, error.clone());
                    return (id, fe_command::Grants::new(), outcome);
                }
            };
            if !preview {
                return (id.clone(), record(&id).granted, Outcome::Off);
            }
            // The world of the minor it needs: a 1.0 plugin is never asked
            // for a later minor's exports.
            let world = match compat::world_for(found.engine) {
                Ok(world) => world,
                Err(error) => {
                    let outcome = Outcome::Failed(StopReason::Load, error.to_string());
                    return (id, fe_command::Grants::new(), outcome);
                }
            };
            let Some(store) = store else {
                let message = tr!("workbench-extensions-plugin-grants-no-state-dir").into();
                let outcome = Outcome::Failed(StopReason::Grants, message);
                return (id, fe_command::Grants::new(), outcome);
            };
            if let Err(error) = store.check_programs(&id) {
                log::warn!("can't check plugin {id}'s programs: {error}");
            }
            let granted = record(&id);
            let decision = decide_with_background(
                store,
                &id,
                plugin.version,
                &plugin.capabilities,
                &plugin.background,
                &path_var,
            );
            let granted = if matches!(decision, Ok(Decision::Load(_))) {
                record(&id)
            } else {
                granted
            };
            let outcome = match decision {
                Ok(Decision::Load(grants)) => match read_component(&plugin.wasm) {
                    Ok(bytes) => Outcome::Load {
                        world,
                        grants,
                        sha256: Sha256::digest(&bytes).into(),
                        bytes,
                        record: Box::new(granted.clone()),
                    },
                    Err(message) => Outcome::Failed(StopReason::Load, message),
                },
                Ok(Decision::Prompt(Prompt::NewPlugin)) => Outcome::Ask(
                    PluginAsk::Install,
                    resolved_programs(&plugin.capabilities, &path_var),
                ),
                Ok(Decision::Escalation {
                    added,
                    keep_running,
                }) => Outcome::Ask(
                    PluginAsk::Escalation {
                        added,
                        keep_running,
                    },
                    resolved_programs(&plugin.capabilities, &path_var),
                ),
                Ok(Decision::Declined) => Outcome::Declined,
                Err(error) => Outcome::Failed(StopReason::Grants, error.to_string()),
            };
            (id, granted.granted, outcome)
        })
        .collect()
}

/// What `id`'s request comes to: its capabilities and its background
/// limits together, decided on the record as it is. Nothing is narrowed or
/// moved to `version` ([`GrantStore::decide`]) until the combined decision
/// loads it, so a pending or declined request leaves the old version's
/// record as it was.
fn decide_with_background(
    store: &GrantStore,
    id: &str,
    version: Version,
    requested: &fe_command::Grants,
    background: &BackgroundLimits,
    path_var: &std::ffi::OsStr,
) -> Result<Decision, kiln_plugin::grants::GrantStoreError> {
    let record = store.get(id)?;
    match evaluate_background(record.as_ref(), requested, background) {
        Decision::Load(_) => store.decide(id, version, requested, path_var),
        other => Ok(other),
    }
}

/// The component at `path`, refused over the read limit.
fn read_component(path: &Path) -> Result<Vec<u8>, String> {
    let limit = Limits::default().max_read_bytes;
    let failed = |error: io::Error| {
        let path = path.display().to_string();
        tr!(
            "workbench-extensions-path-error",
            path = path,
            error = error.to_string()
        )
        .to_string()
    };
    let file = fs::File::open(path).map_err(failed)?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() > limit {
        return Err(tr!(
            "workbench-extensions-plugin-too-large",
            path = path.display().to_string(),
            limit = limit.to_string()
        )
        .into());
    }
    Ok(bytes)
}

/// Sets each plugin's want from what deciding it found, and does it. A
/// version kept running (or loading) while its update waits, or was
/// declined, stays wanted, reloading on new roots with its own grants if it
/// reaches the workspace's files.
fn apply(
    outcomes: Vec<(String, fe_command::Grants, Outcome)>,
    generations: &HashMap<String, u64>,
    cx: &mut App,
) {
    let host = cx.global_mut::<PluginHost>();
    let workspace = host.workspace.clone();
    let mut ids = Vec::new();
    let found: HashMap<&str, &Found> = host
        .found
        .iter()
        .map(|found| (found.id.as_str(), found))
        .collect();
    let mut wants = Vec::new();
    for (id, granted, outcome) in outcomes {
        let Some(found) = found.get(id.as_str()) else {
            continue;
        };
        let pending = |ask: PluginAsk, programs: Vec<ProgramIdentity>| {
            let plugin = found.plugin.as_ref().ok()?;
            Some(PendingPluginGrant {
                id: found.id.clone(),
                name: found.name.clone(),
                version: found.version,
                license: found.license.clone(),
                dir: found.dir.clone(),
                requested: plugin.capabilities.clone(),
                programs,
                background: Some((plugin.background, Ceilings::host())),
                ask,
            })
        };
        let (want, pending) = match outcome {
            Outcome::Off => (Want::Unload(PluginState::PreviewOff), None),
            Outcome::Failed(reason, message) => {
                log::warn!("plugin {id} {reason}: {message}");
                let state = PluginState::Stopped(PluginDiagnostic { reason, message });
                (Want::Unload(state), None)
            }
            Outcome::Load {
                world,
                grants,
                sha256,
                bytes,
                record,
            } => {
                let identity = Identity {
                    sha256,
                    world,
                    version: found.version,
                    workspace: reaches_files(&grants).then(|| workspace.clone()),
                    grants,
                    programs: record.programs.clone(),
                    suspended: record.suspended.keys().cloned().collect(),
                };
                let artifact = Arc::new(Artifact {
                    manifest: found.plugin.clone().expect("only a manifest loads"),
                    bytes,
                    record: *record,
                });
                (Want::Load { identity, artifact }, None)
            }
            Outcome::Ask(PluginAsk::Install, programs) => (
                Want::Unload(PluginState::WaitingForGrant),
                pending(PluginAsk::Install, programs),
            ),
            Outcome::Ask(ask, programs) => (Want::Keep, pending(ask, programs)),
            Outcome::Declined => (Want::Keep, None),
        };
        ids.push(id.clone());
        wants.push((id, granted, want, pending));
    }
    let mut failures = Vec::new();
    for (id, granted, want, pending) in wants {
        // Held, or decided before a hold or a release since, it's left as
        // it is: unloaded, asking nothing, showing no grants read before.
        let stale =
            host.held.contains_key(&id) || host.generations.get(&id) != generations.get(&id);
        let slot = host.slots.entry(id.clone()).or_insert_with(Slot::new);
        slot.gone = false;
        if stale {
            continue;
        }
        if let Want::Unload(failed) = &want
            && let PluginState::Stopped(diagnostic) = failed
            && slot.state != *failed
        {
            failures.push((id.clone(), diagnostic.to_string()));
        }
        slot.granted = granted;
        // Kept: the version it wanted, else the one it runs or is loading,
        // stays wanted, on the roots now if it reaches files.
        let want = match want {
            Want::Keep => {
                let kept = match &slot.want {
                    Want::Load { identity, artifact } => Some((identity.clone(), artifact.clone())),
                    _ => slot.target(),
                };
                match kept {
                    Some((identity, artifact)) => {
                        let identity = Identity {
                            workspace: identity.workspace.as_ref().map(|_| workspace.clone()),
                            ..identity
                        };
                        Want::Load { identity, artifact }
                    }
                    None => Want::Keep,
                }
            }
            want => want,
        };
        // Nothing kept: it waits or was declined, unless it was stopped.
        if matches!(want, Want::Keep) && slot.stopped.is_none() {
            slot.state = match &pending {
                Some(_) => PluginState::WaitingForGrant,
                None => PluginState::Declined,
            };
        }
        slot.set_want(want);
        slot.pending = pending.filter(|pending| !host.answering.contains(&pending.id));
    }
    for (id, slot) in &mut host.slots {
        if !ids.contains(id) {
            slot.gone = true;
            slot.pending = None;
            slot.set_want(Want::Unload(PluginState::PreviewOff));
            ids.push(id.clone());
        }
    }
    invalidate_prompts(cx);
    for (id, message) in failures {
        plugin_log::push(&id, log::Level::Error, message, cx);
    }
    for id in ids {
        drive(&id, cx);
    }
}

/// Whether `grants` reach the workspace's files.
fn reaches_files(grants: &fe_command::Grants) -> bool {
    grants
        .iter()
        .any(|capability| matches!(capability, Capability::FsRead(_) | Capability::FsWrite(_)))
}

/// Starts what plugin `id`'s want needs, unless a load or an unload of it
/// is under way: that one's end drives it again.
fn drive(id: &str, cx: &mut App) {
    let host = cx.global_mut::<PluginHost>();
    let Some(slot) = host.slots.get_mut(id) else {
        return;
    };
    if slot.busy {
        return;
    }
    match &slot.want {
        Want::Keep => {}
        Want::Load { identity, .. } => {
            let stopped = (slot.stopped.as_ref())
                .filter(|(stopped, _)| stopped == identity)
                .map(|(_, diagnostic)| diagnostic.clone());
            let running = (slot.loaded.as_ref()).is_some_and(|loaded| loaded.identity == *identity);
            match stopped {
                None if running => slot.state = PluginState::Running,
                None => start_load(id, cx),
                Some(_) if slot.loaded.is_some() => start_unload(id, cx),
                Some(diagnostic) => slot.state = PluginState::Stopped(diagnostic),
            }
        }
        Want::Unload(state) => {
            if slot.loaded.is_some() {
                start_unload(id, cx);
            } else {
                slot.state = state.clone();
                if slot.gone {
                    host.slots.remove(id);
                }
            }
        }
    }
    cx.refresh_windows();
}

/// Takes plugin `id`'s load off the command host and out of the palette,
/// returning it to be shut down.
fn withdraw(id: &str, host: &mut PluginHost) -> Option<Loaded> {
    let loaded = host.slots.get_mut(id)?.loaded.take()?;
    if let Some(commands) = &host.commands {
        commands.unload(id);
    }
    loaded.inbox.close();
    // Its jobs are cancelled now: their runs end as their workers do.
    if let Some(jobs) = &loaded.jobs {
        jobs.detach();
    }
    // A request waiting on a language server is dropped now: the plugin's
    // mutex is held by the call that waits, so shutdown can't do it first.
    lsp_requests().unload(id);
    // Its language providers go, and their items' follow-ups reach nothing.
    languages().unload(id);
    Some(loaded)
}

/// Unloads plugin `id`'s load off the main thread, then puts it in the
/// state its want says.
fn start_unload(id: &str, cx: &mut App) {
    let host = cx.global_mut::<PluginHost>();
    let Some(loaded) = withdraw(id, host) else {
        return;
    };
    host.slots.get_mut(id).expect("withdrawn").busy = true;
    plugin_paint::unload(id, cx);
    plugin_diagnostics::unload(id, cx);
    plugin_format::unload(id, cx);
    plugin_panel::unload(id, cx);
    // Its schema goes, so its settings problems go with it.
    republish_plugin_settings(cx);
    kiln::host_keys::remove(cx, id);
    let shut_down = cx.background_spawn(async move { lock(&loaded.plugin).shutdown() });
    let id = id.to_owned();
    cx.spawn(async move |cx| {
        shut_down.await;
        cx.update(|cx| {
            let host = cx.global_mut::<PluginHost>();
            let mut shut_down = tr!("workbench-extensions-plugin-shut-down");
            if let Some(slot) = host.slots.get_mut(&id) {
                slot.busy = false;
                if let Want::Unload(state) = &slot.want {
                    slot.state = state.clone();
                }
                shut_down = match &slot.state {
                    _ if slot.gone => tr!("workbench-extensions-plugin-shut-down-uninstalled"),
                    PluginState::PreviewOff => {
                        tr!("workbench-extensions-plugin-shut-down-preview-off")
                    }
                    _ => shut_down,
                };
            }
            plugin_log::push(&id, log::Level::Info, shut_down.to_string(), cx);
            drive(&id, cx);
        });
    })
    .detach();
}

/// Loads plugin `id` as its want says, off the main thread: what ran
/// before is shut down first. Then it runs, its commands listed, or stops
/// with why, unless it was cancelled.
fn start_load(id: &str, cx: &mut App) {
    static LOADS: AtomicU64 = AtomicU64::new(0);
    let builtin = cx
        .global::<PluginHost>()
        .commands
        .is_none()
        .then(|| builtin_commands(cx));
    if let Some(builtin) = builtin {
        let (bridge, jobs) = Bridge::new();
        let commands = CommandHost::new(builtin.iter().cloned(), bridge.dispatcher());
        let namespaces: HashSet<&str> = builtin.iter().map(CommandId::namespace).collect();
        namespaces
            .into_iter()
            .for_each(|namespace| commands.reserve(namespace));
        commands.set_workspace(Workspace {
            roots: cx.global::<PluginHost>().workspace.clone(),
        });
        crate::plugin_bridge::serve(jobs, &commands, cx);
        let wait = cx.global::<PluginHost>().limits.call_deadline;
        plugin_language::install(languages(), &bridge, wait);
        let host = cx.global_mut::<PluginHost>();
        host.commands = Some(commands);
        host.bridge = Some(bridge);
    }
    let paint = plugin_paint::paint(cx);
    let formatting = plugin_format::formatting(cx);
    let user_limits = cx
        .try_global::<kiln::GlobalSettings<fe_config::Settings>>()
        .and_then(|global| global.settings().extensions.plugin_limits.get(id).cloned());
    let host = cx.global_mut::<PluginHost>();
    let old = withdraw(id, host);
    let reload = old.is_some();
    let dirs = host.dirs.clone();
    if host.cache.is_none() {
        host.cache = dirs
            .as_ref()
            .map(|dirs| Arc::new(ComponentCache::new(dirs.cache.join(CACHE_DIR))));
    }
    // The artifact's own manifest, not the newest one found: a version kept
    // running while an update waits reloads with its own limits.
    let manifest_background = match &host.slots.get(id).map(|slot| &slot.want) {
        Some(Want::Load { artifact, .. }) => artifact.manifest.background,
        _ => BackgroundLimits::default(),
    };
    let (limits, background) = effective_limits(
        host.limits,
        &manifest_background,
        user_limits.as_ref(),
        &Ceilings::host(),
    );
    let context = LoadContext {
        cache: host.cache.clone(),
        commands: host.commands.clone().expect("made above"),
        bridge: host.bridge.clone().expect("made above"),
        limits,
        secrets: host.secrets.clone(),
        secrets_index: dirs
            .as_ref()
            .map(|dirs| dirs.state.join(SECRETS_INDEX_FILE)),
        store: dirs.map(|dirs| GrantStore::new(dirs.state.join(GRANTS_FILE))),
        workspace: Workspace {
            roots: host.workspace.clone(),
        },
        open_roots: host.open_roots.clone(),
        record: record(host),
        paint,
        ticker,
    };
    if old.is_some() {
        plugin_paint::unload(id, cx);
        plugin_diagnostics::unload(id, cx);
        plugin_format::unload(id, cx);
        plugin_panel::unload(id, cx);
    }
    let host = cx.global_mut::<PluginHost>();
    #[cfg(test)]
    let gate = host.load_gate.clone();
    let slot = host.slots.get_mut(id).expect("driven");
    let Want::Load { identity, artifact } = &slot.want else {
        return;
    };
    let (identity, artifact) = (identity.clone(), artifact.clone());
    let cancel = Arc::new(AtomicBool::new(false));
    slot.busy = true;
    slot.loading = Some(Loading {
        identity: identity.clone(),
        artifact: artifact.clone(),
        cancel: cancel.clone(),
    });
    let load = LOADS.fetch_add(1, Ordering::Relaxed) + 1;
    let grants = identity.grants.clone();
    let identity_world = identity.world;
    let loading_artifact = artifact.clone();
    let hub = host.jobs.clone();
    let loading = cx.background_spawn(async move {
        #[cfg(test)]
        if let Some(gate) = gate {
            gate.recv().await.ok();
        }
        if let Some(old) = old {
            lock(&old.plugin).shutdown();
        }
        let started = context.load_with(
            &loading_artifact,
            identity_world,
            &grants,
            &cancel,
            &formatting,
            background.data_quota(),
            Some((&hub, background)),
        );
        let jobs = match &started {
            Ok((plugin, ..)) => {
                let mut plugin = lock(plugin);
                plugin.background = background;
                plugin.jobs.clone()
            }
            Err(_) => None,
        };
        (started, jobs)
    });
    let id = id.to_owned();
    cx.spawn(async move |cx| {
        let (loaded, jobs) = loading.await;
        let loaded = Finished {
            load,
            identity,
            artifact,
            reload,
            loaded,
            jobs,
        };
        cx.update(|cx| loaded_plugin(&id, loaded, cx));
    })
    .detach();
}

/// A plugin a load started: it, its commands and its events.
type Started = (Arc<Mutex<HostedPlugin>>, Vec<PluginCommand>, Inbox);

/// Why a load didn't start a plugin.
enum LoadFailure {
    /// It was cancelled: nothing of it ran.
    Cancelled,
    Failed(String),
}

/// A load finished: which of the session it is, what it loaded, whether it
/// replaced a version running, and its plugin or why it didn't start.
struct Finished {
    load: u64,
    identity: Identity,
    artifact: Arc<Artifact>,
    reload: bool,
    loaded: Result<Started, LoadFailure>,
    /// Its background jobs, if it runs them.
    jobs: Option<plugin_jobs::JobsLoad>,
}

/// What a load finished with: its plugin running, or why it stopped, which
/// the plugin's log says. A load the slot no longer wants changes nothing
/// but what runs, which its want then replaces.
fn loaded_plugin(id: &str, finished: Finished, cx: &mut App) {
    let Finished {
        load,
        identity,
        artifact,
        reload,
        loaded,
        jobs,
    } = finished;
    let version = identity.version;
    let mut diagnostic = None;
    let host = cx.global_mut::<PluginHost>();
    let Some(slot) = host.slots.get_mut(id) else {
        return;
    };
    slot.busy = false;
    slot.loading = None;
    let wanted = match &slot.want {
        Want::Load {
            identity: wanted, ..
        } => *wanted == identity,
        Want::Keep => true,
        Want::Unload(_) => false,
    };
    let mut listed = Vec::new();
    let mut inbox = None;
    let mut panels = None;
    match loaded {
        Ok((plugin, commands, events)) => {
            if wanted {
                inbox = Some(events.clone());
                panels = Some(artifact.manifest.panels.clone());
            }
            let loaded = Loaded {
                load,
                identity,
                artifact,
                plugin,
                commands,
                inbox: events,
                jobs,
            };
            if wanted && host.listed.insert(load) {
                let flag = ContextPredicate::identifier(loaded.flag());
                listed = loaded
                    .commands
                    .iter()
                    .map(|command| {
                        let mut meta: CommandMeta = command.meta().clone();
                        meta.context = Some(match meta.context.take() {
                            Some(context) => {
                                ContextPredicate::And(Box::new(flag.clone()), Box::new(context))
                            }
                            None => flag.clone(),
                        });
                        meta
                    })
                    .collect();
            }
            let slot = host.slots.get_mut(id).expect("found above");
            slot.loaded = Some(loaded);
            if wanted {
                slot.stopped = None;
                slot.state = PluginState::Running;
                let (major, minor, patch) = version;
                let version = format!("{major}.{minor}.{patch}");
                let done = match reload {
                    true => tr!("workbench-extensions-plugin-reloaded", version = version),
                    false => tr!("workbench-extensions-plugin-loaded", version = version),
                };
                diagnostic = Some((log::Level::Info, done.into()));
            }
        }
        Err(LoadFailure::Cancelled) => {}
        Err(LoadFailure::Failed(message)) => {
            log::warn!("plugin {id} failed to load: {message}");
            if wanted {
                let stopped = PluginDiagnostic {
                    reason: StopReason::Load,
                    message,
                };
                diagnostic = Some((log::Level::Error, stopped.to_string()));
                slot.stopped = Some((identity, stopped.clone()));
                slot.state = PluginState::Stopped(stopped);
            }
        }
    }
    if let Some((level, message)) = diagnostic {
        plugin_log::push(id, level, message, cx);
    }
    if !listed.is_empty() {
        kiln_shell::command_palette::add_commands(cx, listed);
    }
    if let Some(inbox) = inbox {
        let stopped = inbox.stopped();
        let stopped_id = id.to_owned();
        cx.spawn(async move |cx| {
            if let Ok(diagnostic) = stopped.recv().await {
                cx.update(|cx| stopped_running(&stopped_id, load, diagnostic, cx));
            }
        })
        .detach();
        plugin_events::add(inbox, cx);
    }
    // Its panels, in each window's docks.
    if let Some(panels) = panels {
        plugin_panel::attach(id, &panels, cx);
    }
    // Its settings schema, and the problems in the files it now knows about.
    republish_plugin_settings(cx);
    // Its key bindings, now that `init` has said which commands it really
    // registered. Called even when the load failed or is not the one
    // wanted, so a load replacing a running one leaves none of its keys
    // behind (T2106).
    set_bindings(id, wanted, cx);
    drive(id, cx);
}

/// Whether any keystroke of `keys` carries this platform's secondary
/// modifier: cmd on macOS and ctrl elsewhere, as `secondary` in a keymap
/// file resolves.
fn carries_secondary(keys: &KeySequence) -> bool {
    // `Os::secondary_is_cmd` is where this is decided for keymaps, so a
    // plugin's keys are judged by the same rule rather than a copy of it.
    let cmd = kiln::core::Os::current().secondary_is_cmd();
    (keys.keystrokes().iter()).any(|keystroke| match cmd {
        true => keystroke.modifiers.cmd,
        false => keystroke.modifiers.ctrl,
    })
}

/// Whether `keys` and a binding the app or kiln ships are the same keys,
/// or either starts the other.
///
/// All three cases take something away: the same keys shadow the built-in;
/// keys that start it make a chord of it unreachable; and keys it starts
/// could never be reached themselves. Contexts are deliberately not
/// consulted - a plugin must not have the app's shortcut anywhere.
fn overlaps_builtin(keys: &KeySequence, builtin: &[KeySequence]) -> bool {
    let wanted = keys.keystrokes();
    builtin.iter().any(|theirs| {
        let theirs = theirs.keystrokes();
        wanted.starts_with(theirs) || theirs.starts_with(wanted)
    })
}

/// Sets plugin `id`'s declared key bindings as its own host layer, having
/// dropped the ones the host must not set: one naming a command the
/// plugin's `init` never registered, and one carrying the secondary
/// modifier whose keys a built-in binding already has. Each drop is a
/// warning in the plugin's own log naming the keys and why, and the rest
/// of the plugin loads (T2106).
///
/// The commands it did register go in whether or not it declared any
/// binding of its own, so a binding the USER writes to one of them binds
/// as soon as the plugin loads, with no edit to their keymap.
fn set_bindings(id: &str, wanted: bool, cx: &mut App) {
    let loaded = match wanted {
        true => (cx.try_global::<PluginHost>())
            .and_then(|host| host.slots.get(id))
            .and_then(|slot| slot.loaded.as_ref()),
        // Not the load wanted, or it failed: it has no keys here.
        false => None,
    };
    let Some(loaded) = loaded else {
        kiln::host_keys::remove(cx, id);
        return;
    };
    let declared = loaded.artifact.manifest.bindings.clone();
    let registered: Vec<CommandId> = (loaded.commands.iter())
        .map(|command| command.id().clone())
        .collect();
    let builtin = match declared.is_empty() {
        // Nothing to check against, and reading them is not free.
        true => Vec::new(),
        false => kiln::host_keys::builtin_keys(cx),
    };
    let mut bindings = Vec::new();
    let mut refused = Vec::new();
    for declaration in &declared {
        let keys = declaration.keys.to_string();
        // The manifest only accepts a well-formed id in the plugin's own
        // namespace, so this cannot fail for a manifest the host loaded.
        let Ok(command) = CommandId::parse(&declaration.command) else {
            continue;
        };
        if !registered.contains(&command) {
            refused.push(
                tr!(
                    "workbench-extensions-plugin-binding-unregistered",
                    keys = keys,
                    command = declaration.command.clone()
                )
                .to_string(),
            );
            continue;
        }
        if carries_secondary(&declaration.keys) && overlaps_builtin(&declaration.keys, &builtin) {
            refused
                .push(tr!("workbench-extensions-plugin-binding-builtin", keys = keys).to_string());
            continue;
        }
        bindings.push(kiln::host_keys::HostBinding {
            keys: declaration.keys.clone(),
            command,
            context: declaration.context.clone(),
        });
    }
    for warning in refused {
        plugin_log::push(id, log::Level::Warn, warning, cx);
    }
    kiln::host_keys::set(cx, id, bindings, registered);
}

/// Plugin `id`'s running load, for a test to call into.
#[cfg(test)]
pub(crate) fn plugin_handle(id: &str, cx: &App) -> Option<kiln_plugin::commands::PluginHandle> {
    let host = cx.try_global::<PluginHost>()?;
    let handle: kiln_plugin::commands::PluginHandle =
        host.slots.get(id)?.loaded.as_ref()?.plugin.clone();
    Some(handle)
}

/// The open buffers as a plugin reaches them, for a test to call into.
#[cfg(test)]
pub(crate) fn bridge_buffers(cx: &App) -> Option<Box<dyn fe_plugin::editor::BufferAccess>> {
    let host = cx.try_global::<PluginHost>()?;
    let bridge = host.bridge.as_ref()?;
    Some(bridge.buffers(CallDeadline::default(), host.limits.call_deadline))
}

/// Plugin `id`'s running load's events, for a test to watch.
#[cfg(test)]
pub(crate) fn plugin_inbox(id: &str, cx: &App) -> Option<Inbox> {
    let host = cx.try_global::<PluginHost>()?;
    Some(host.slots.get(id)?.loaded.as_ref()?.inbox.clone())
}

/// Whether load `load` of plugin `id` is the one running.
fn is_current_load(id: &str, load: u64, cx: &App) -> bool {
    (cx.try_global::<PluginHost>())
        .and_then(|host| host.slots.get(id)?.loaded.as_ref())
        .is_some_and(|loaded| loaded.load == load)
}

/// Load `load` of plugin `id` was unloaded by a call into it, as
/// `diagnostic` says: it stops, its commands withdrawn.
fn stopped_running(id: &str, load: u64, diagnostic: Diagnostic, cx: &mut App) {
    if !is_current_load(id, load, cx) {
        return;
    }
    let host = cx.global_mut::<PluginHost>();
    let loaded = withdraw(id, host).expect("current");
    let slot = host.slots.get_mut(id).expect("current");
    let diagnostic = PluginDiagnostic::from(diagnostic);
    slot.stopped = Some((loaded.identity, diagnostic.clone()));
    slot.state = PluginState::Stopped(diagnostic.clone());
    let stopped = tr!(
        "workbench-extensions-plugin-log-stopped",
        diagnostic = diagnostic.to_string()
    );
    plugin_log::push(id, log::Level::Error, stopped.to_string(), cx);
    plugin_paint::unload(id, cx);
    plugin_diagnostics::unload(id, cx);
    plugin_format::unload(id, cx);
    plugin_panel::unload(id, cx);
    kiln::host_keys::remove(cx, id);
    cx.refresh_windows();
}

/// The app's commands, which no plugin may register or share a namespace
/// with.
fn builtin_commands(cx: &App) -> Vec<CommandId> {
    let mut ids: Vec<CommandId> = kiln::platform::commands::app_command_list(cx)
        .into_iter()
        .map(|meta| meta.id)
        .chain(
            kiln::platform::command_actions::typed_commands(cx)
                .into_iter()
                .map(|typed| typed.id),
        )
        .chain(crate::command_list().into_iter().map(|meta| meta.id))
        .collect();
    ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    ids.dedup();
    ids
}

/// A plugin's settings layers: the user's file, and an open root's project file. Read at each
/// call, so an edit shows at once. A root's trust is the workbench's, kept current by
/// `workspace_changed`.
struct FeSettings {
    id: String,
    open: OpenRoots,
}

/// The settings slice of a plugin's store, interactive or a job's worker.
fn settings_state(
    schema: &Arc<kiln_plugin::settings::SettingsSchema>,
    id: &str,
    open: &OpenRoots,
) -> kiln_plugin::settings::State {
    let source = FeSettings {
        id: id.to_owned(),
        open: open.clone(),
    };
    kiln_plugin::settings::State::new(kiln_plugin::settings::PluginSettings::new(
        schema.clone(),
        Arc::new(source),
    ))
}

/// The open root a plugin names by its guest path `guest`, under `rules`, with its trust: the
/// root whose guest form it is, never a nearest or first root.
fn find_open_root(
    open: &[(PathBuf, bool)],
    guest: &str,
    rules: kiln_plugin::paths::Rules,
) -> Option<(PathBuf, bool)> {
    open.iter()
        .find(|(host, _)| {
            kiln_plugin::paths::to_guest(&host.to_string_lossy(), rules)
                .is_ok_and(|mapped| mapped == guest)
        })
        .cloned()
}

impl kiln_plugin::settings::SettingsSource for FeSettings {
    fn user(&self) -> toml::Table {
        let text = fe_config::paths::user_settings_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        fe_config::settings::plugin_table(&text, &self.id)
    }

    fn project(&self, root: &str) -> Option<kiln_plugin::settings::ProjectSettings> {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let (root, trusted) = find_open_root(&open, root, kiln_plugin::paths::Rules::HOST)?;
        drop(open);
        // Read even if untrusted: the resolver drops its keys and says why.
        let text = std::fs::read_to_string(fe_config::paths::project_settings_path(&root))
            .unwrap_or_default();
        Some(kiln_plugin::settings::ProjectSettings {
            trusted,
            table: fe_config::settings::plugin_table(&text, &self.id),
        })
    }
}

/// What a load needs from the host.
struct LoadContext {
    cache: Option<Arc<ComponentCache>>,
    commands: CommandHost,
    bridge: Bridge,
    limits: Limits,
    secrets: Arc<dyn SecretStore>,
    secrets_index: Option<PathBuf>,
    /// Where a spawn grant whose program changed is suspended.
    store: Option<GrantStore>,
    workspace: Workspace,
    open_roots: OpenRoots,
    record: Record,
    /// What its decorations and status items are drawn from, and its
    /// diagnostics shown from.
    paint: Paint,
    /// Starts what enforces the plugin's call deadline.
    ticker: fn(&PluginEngine) -> Result<(), String>,
}

impl LoadContext {
    /// As [`Self::load_with`], against the current world, its formatters on
    /// formatting of their own that nothing asks.
    #[cfg(test)]
    fn load(
        &self,
        artifact: &Artifact,
        grants: &fe_command::Grants,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Started, LoadFailure> {
        let formatting = PluginFormatting::default();
        let quota = artifact.manifest.background.data_quota();
        let hub = plugin_jobs::JobsHub::default();
        let background = Some((&hub, artifact.manifest.background));
        self.load_with(
            artifact,
            World::CURRENT,
            grants,
            cancel,
            &formatting,
            quota,
            background,
        )
    }

    /// Compiles and starts `artifact`'s plugin against `world` with
    /// `grants`, its formatters registered on `formatting` and its data
    /// store held to `data_quota` bytes, unless `cancel` is set first:
    /// blocking, for the background executor. With the `jobs` capability,
    /// its jobs go to `jobs`'s hub under its background limits.
    #[allow(clippy::too_many_arguments)]
    fn load_with(
        &self,
        artifact: &Artifact,
        world: World,
        grants: &fe_command::Grants,
        cancel: &Arc<AtomicBool>,
        formatting: &PluginFormatting,
        data_quota: u64,
        jobs: Option<(&plugin_jobs::JobsHub, BackgroundLimits)>,
    ) -> Result<Started, LoadFailure> {
        let cancelled = || cancel.load(Ordering::Acquire);
        let failed = |message: String| {
            if cancelled() {
                LoadFailure::Cancelled
            } else {
                LoadFailure::Failed(message)
            }
        };
        if cancelled() {
            return Err(LoadFailure::Cancelled);
        }
        let id = &artifact.manifest.id;
        let engine = PluginEngine::shared().map_err(|error| failed(error.to_string()))?;
        let limits = self.limits;
        let mut kiln = bindings::HostState::new(guest_log(id, self.record.clone()));
        kiln.commands = kiln_plugin::commands::State::new(id, grants, &self.commands)
            .map_err(|error| failed(error.to_string()))?;
        if let Some(index) = &self.secrets_index {
            let service = fe_config::paths::app_id().reverse_dns;
            let secrets = PluginSecrets::new(self.secrets.clone(), service, id.clone(), index);
            kiln.secrets = kiln_plugin::secrets::State::new(secrets);
        }
        // The data store sits beside the secrets' index, in the state directory.
        if let Some(state_dir) = self.secrets_index.as_deref().and_then(Path::parent) {
            // The directory's one counter, shared with Clear Data and, once jobs run from
            // here, with each worker store: counted from disk at every load.
            let data = PluginData::open(state_dir, id)
                .map_err(|error| failed(crate::plugin_manage::error_text(&error).to_owned()))?;
            // The quota in force, the manifest's or the user's over it, set on the store the
            // plugin runs with, before its `init` can write.
            data.set_quota(data_quota);
            kiln.data = kiln_plugin::data::State::new(data);
        }
        if let Some(schema) = &artifact.manifest.settings {
            kiln.settings = settings_state(schema, id, &self.open_roots);
        }
        kiln.net = kiln_plugin::net::State::new(grants, &limits, Box::new(FeNet::new(grants)));
        // A program run has its own limit, which the call's deadline doesn't count.
        let process = kiln_plugin::process::State::new(artifact.record.clone(), &limits);
        kiln.process = match &self.store {
            Some(store) => process.recorded_in(store.clone(), id),
            None => process,
        };
        // Its workers' commands and data counter are this load's.
        let job_commands = jobs.is_some().then(|| kiln.commands.for_jobs());
        let job_data = kiln.data.clone();
        // The buffers' wait doesn't count the time the call's program runs
        // took either.
        let deadline = CallDeadline::new(kiln.program_runs.clone());
        let buffers = self.bridge.buffers(deadline.clone(), limits.call_deadline);
        let shown = self.bridge.buffers(deadline.clone(), limits.call_deadline);
        let checked = self.bridge.buffers(deadline.clone(), limits.call_deadline);
        // A new load of the plugin's formatters, bound before the plugin is
        // made: a request asks it once it is.
        let bound = LateHandle::default();
        let formatters = formatting.state(id, grants, &self.commands);
        formatters.bind(bound.handle());
        // So are its language providers.
        let language = fe_plugin::language::State::new(id, grants, languages());
        language.bind(Arc::new(Mutex::new(bound.clone())));
        let host = fe_plugin::HostState {
            kiln,
            editor: fe_plugin::editor::State::new(id, grants, &limits, buffers),
            decorations: self.paint.decorations(id, grants, shown),
            diagnostics: self.paint.diagnostics(id, grants, checked),
            formatting: formatters,
            language,
            navigation: fe_plugin::navigation::State::new(
                grants,
                self.bridge
                    .navigator(deadline.clone(), limits.call_deadline),
            ),
            status: self.paint.status(id, grants),
            panels: {
                let declared: Vec<String> = (artifact.manifest.panels.iter())
                    .map(|panel| panel.id.clone())
                    .collect();
                fe_plugin::panels::State::new(id, grants, &declared, plugin_panel::views())
            },
            lsp: {
                let (dir, declared) = own_servers(id);
                fe_plugin::lsp::State::new(
                    id,
                    grants,
                    declared,
                    lsp_requests(),
                    self.bridge
                        .lsp(deadline.clone(), limits.call_deadline, dir, cancel.clone()),
                )
            },
        };
        // Its workers' slices are made as these are, sharing this load's data counter and its
        // attachments: what they publish is this load's.
        let jobs = jobs.zip(job_commands).map(|((hub, background), commands)| {
            let shared = LoadShared {
                commands,
                data: job_data,
                decorations: host.decorations.shared(),
                diagnostics: host.diagnostics.shared(),
                status: host.status.shared(),
                panels: host.panels.shared(),
            };
            let workers = self.worker_data(
                id,
                grants,
                limits,
                &artifact.record,
                shared,
                artifact.manifest.settings.clone(),
            );
            (hub.clone(), background, workers)
        });
        let unloader = host.lsp.unloader();
        let inbox = Inbox::new(&limits);
        // A load's panels queue their events, and tick, afresh: the queue is
        // the process's, by id, and one an earlier host left (as a test's
        // app does, never unloading) holds that host's clock in its runtime,
        // which would take this load's ticks for too soon. A reload has
        // unloaded it already; its panels come once this load runs.
        plugin_panel::events().unload(id);
        let plugin = HostedPlugin::load(
            engine,
            self.cache.as_deref(),
            &artifact.bytes,
            world,
            id,
            grants,
            limits,
            host,
            inbox.clone(),
            deadline,
            self.paint.clone(),
            &self.workspace,
            self.record.clone(),
            self.ticker,
            cancel.clone(),
            jobs,
        )
        .map_err(|error| {
            // Whatever its `init` set before it failed goes with it: its
            // panels' views and events too, kept for every load by id.
            self.paint.forget(id);
            formatting.forget(id);
            languages().unload(id);
            plugin_panel::views().unload(id);
            plugin_panel::events().unload(id);
            failed(error.to_string())
        })?;
        let mut plugin = plugin;
        plugin.lsp = unloader;
        let plugin = Arc::new(Mutex::new(plugin));
        bound.set(&plugin);
        let handle: kiln_plugin::commands::PluginHandle = plugin.clone();
        let commands = self.commands.commands(id, &handle);
        Ok((plugin, commands, inbox))
    }

    /// What each of plugin `id`'s worker stores runs against: its kiln
    /// slices as its interactive store's are made, under `grants`, with what
    /// it shares with its load (`shared`): the commands' worker slice, the
    /// data store's counter, and the load's own decorations, diagnostics and
    /// status items, so what it publishes is the load's; the buffers as the
    /// editor's are, its waits there cut short as the job is stopped; no
    /// formatters or language servers. Its program runs may take the job's
    /// wall time, and its memory is the job's.
    fn worker_data(
        &self,
        id: &str,
        grants: &fe_command::Grants,
        limits: Limits,
        record: &GrantRecord,
        shared: LoadShared,
        settings: Option<Arc<kiln_plugin::settings::SettingsSchema>>,
    ) -> plugin_jobs::WorkerData {
        let open_roots = self.open_roots.clone();
        let (id, grants, record) = (id.to_owned(), grants.clone(), record.clone());
        let (secrets, secrets_index) = (self.secrets.clone(), self.secrets_index.clone());
        let (store, lines) = (self.store.clone(), self.record.clone());
        let (bridge, paint) = (self.bridge.clone(), self.paint.clone());
        Arc::new(move |launch: &kiln_plugin::jobs::Launch| {
            let mut kiln = bindings::HostState::new(guest_log(&id, lines.clone()));
            kiln.commands = shared.commands.state();
            if let Some(index) = &secrets_index {
                let service = fe_config::paths::app_id().reverse_dns;
                let secrets = PluginSecrets::new(secrets.clone(), service, id.clone(), index);
                kiln.secrets = kiln_plugin::secrets::State::new(secrets);
            }
            kiln.data = shared.data.clone();
            if let Some(schema) = &settings {
                kiln.settings = settings_state(schema, &id, &open_roots);
            }
            kiln.net =
                kiln_plugin::net::State::new(&grants, &limits, Box::new(FeNet::new(&grants)));
            let workspace = Workspace {
                roots: launch.roots.clone(),
            };
            let process = kiln_plugin::process::State::new(record.clone(), &limits);
            let process = match &store {
                Some(store) => process.recorded_in(store.clone(), &id),
                None => process,
            };
            // Its programs run as long as its wall time allows, and may start in the roots
            // preopened for it, as kiln-plugin's runner has them.
            let roots = kiln_plugin::process_stream::preopened(&grants, &workspace);
            kiln.process = process.with_deadline(launch.wall).with_roots(roots);
            kiln.jobs = kiln_plugin::jobs::State::worker(launch.control.clone());
            let deadline = CallDeadline::new(kiln.program_runs.clone());
            // A cancelled job stops waiting on the main thread at once, and what it handed
            // there and wasn't started never runs.
            let control = launch.control.clone();
            let cancelled: Cancelled = Arc::new(move || control.is_cancelled());
            let buffers = || {
                let deadline = deadline.clone();
                bridge.buffers_unless(deadline, limits.call_deadline, cancelled.clone())
            };
            let versions = || paint.versions(buffers());
            let host = fe_plugin::HostState {
                kiln,
                editor: fe_plugin::editor::State::new(&id, &grants, &limits, buffers()),
                decorations: (shared.decorations.as_ref())
                    .map(|load| fe_plugin::decorations::State::worker(load, versions()))
                    .unwrap_or_default(),
                diagnostics: (shared.diagnostics.as_ref())
                    .map(|load| fe_plugin::diagnostics::State::worker(load, versions()))
                    .unwrap_or_default(),
                formatting: fe_plugin::formatting::State::default(),
                language: fe_plugin::language::State::default(),
                // A job delivers no user's act: it opens nothing.
                navigation: fe_plugin::navigation::State::worker(&grants),
                // A job may fill the load's panels as it works.
                panels: (shared.panels.as_ref())
                    .map(fe_plugin::panels::State::worker)
                    .unwrap_or_default(),
                status: (shared.status.as_ref())
                    .map(fe_plugin::status::State::worker)
                    .unwrap_or_default(),
                lsp: fe_plugin::lsp::State::default(),
            };
            let memory = Limits {
                memory_bytes: usize::try_from(launch.memory_bytes).unwrap_or(usize::MAX),
                ..limits
            };
            Data {
                host,
                inbox: Inbox::new(&limits),
                wasi: kiln_plugin::runner::wasi_context(&grants, &workspace),
                table: ResourceTable::new(),
                limiter: StoreLimiter::new(&memory),
                deadline: None,
                call_deadline: deadline,
                timed_out: false,
                paint: paint.clone(),
                painted: false,
                imported: false,
                worker: None,
                jobs: None,
            }
        })
    }
}

/// What a load's worker stores share with it: its commands' worker slice, its data store's
/// counter, and its decorations, diagnostics and status attachments, none for a slice the load
/// doesn't have.
struct LoadShared {
    commands: kiln_plugin::commands::JobCommands,
    data: kiln_plugin::data::State,
    decorations: Option<fe_plugin::decorations::SharedLoad>,
    diagnostics: Option<fe_plugin::diagnostics::SharedLoad>,
    status: Option<fe_plugin::status::SharedLoad>,
    panels: Option<fe_plugin::panels::SharedLoad>,
}

/// Every plugin's waiting language-server requests, which the plugins' lsp slices share.
pub(crate) fn languages() -> &'static fe_plugin::language::Languages {
    static LANGUAGES: OnceLock<fe_plugin::language::Languages> = OnceLock::new();
    LANGUAGES.get_or_init(|| {
        fe_plugin::language::Languages::new(|plugin, message| log::warn!("{plugin}: {message}"))
    })
}

pub(crate) fn lsp_requests() -> &'static fe_plugin::lsp::LspRequests {
    static REQUESTS: OnceLock<fe_plugin::lsp::LspRequests> = OnceLock::new();
    REQUESTS.get_or_init(fe_plugin::lsp::LspRequests::new)
}

/// Where each plugin's extension is and the language server names it declares, by plugin id, as
/// last found. The names only filter: whether a server is the extension's own is decided at each
/// call ([`crate::plugin_bridge`]'s `plugin_lsp`).
type OwnServers = HashMap<String, (PathBuf, Vec<String>)>;

fn own_server_map() -> &'static Mutex<OwnServers> {
    static OWN: OnceLock<Mutex<OwnServers>> = OnceLock::new();
    OWN.get_or_init(Mutex::default)
}

fn own_servers(id: &str) -> (PathBuf, Vec<String>) {
    lock(own_server_map()).get(id).cloned().unwrap_or_default()
}

/// Where the plugins' lifecycle and logs go: the `log` crate, each
/// plugin's log its own lines, and under test the host's record too.
#[derive(Clone)]
struct Record {
    logs: PluginLogs,
    #[cfg(test)]
    lines: Arc<Mutex<Vec<String>>>,
}

impl Record {
    fn push(&self, line: String) {
        log::debug!(target: "kiln_plugin::guest", "{line}");
        #[cfg(test)]
        lock(&self.lines).push(line);
    }
}

fn record(host: &PluginHost) -> Record {
    Record {
        logs: host.logs.clone(),
        #[cfg(test)]
        lines: host.record.clone(),
    }
}

/// Plugin `id`'s logs, to the `log` crate under the `kiln_plugin::guest`
/// target, to its own log, and to `record`, with the thread they came from.
fn guest_log(id: &str, record: Record) -> LogSink {
    let id = id.to_owned();
    Box::new(move |level, message| {
        let level = match level {
            Level::Trace => log::Level::Trace,
            Level::Debug => log::Level::Debug,
            Level::Info => log::Level::Info,
            Level::Warn => log::Level::Warn,
            Level::Error => log::Level::Error,
        };
        log::log!(target: "kiln_plugin::guest", level, "{id}: {message}");
        record.logs.push(&id, level, message.as_str());
        let thread = thread::current().name().unwrap_or_default().to_owned();
        record.push(format!("log {id} on {thread}: {message}"));
    })
}

/// The name of plugin `id`'s threads, its own and its jobs' workers: shown
/// only in debuggers.
fn thread_name(id: &str) -> String {
    format!("plugin {id}")
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A workbench's follow of the plugins: asks about one waiting for a grant
/// when its window is active, and keeps the trusted roots up to date.
pub(crate) struct PluginPrompt {
    _subscriptions: [Subscription; 4],
}

impl PluginPrompt {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workbench>) -> Self {
        let activation = cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                // Activated, it asks again about what it was dismissed for.
                let me = window.window_handle().window_id();
                let asking = cx.default_global::<Asking>();
                asking.dismissed.retain(|(_, window)| *window != me);
            }
            ask_in(window, cx);
            // Another window's editor may have focus now.
            cx.defer(plugin_events::sync);
        });
        let changed = cx.observe_global_in::<PluginHost>(window, |_, window, cx| {
            ask_in(window, cx);
            cx.notify();
        });
        let workbench = cx.entity();
        let trust = cx.subscribe(&workbench, |_, _, _: &TrustChanged, cx| {
            cx.defer(workspace_changed);
        });
        let root = cx.subscribe(&workbench, |_, _, _: &RootChanged, cx| {
            cx.defer(workspace_changed);
        });
        cx.on_release(|_, cx| cx.defer(workspace_changed)).detach();
        cx.defer_in(window, |_, window, cx| {
            ask_in(window, cx);
            workspace_changed(cx);
        });
        Self {
            _subscriptions: [activation, changed, trust, root],
        }
    }
}

/// A prompt a window shows.
struct Prompting {
    window: WindowId,
    shown: PendingPluginGrant,
    /// Dropped, it stops the prompt: its answer decides nothing, and a
    /// full-access prompt after it isn't shown.
    _cancel: oneshot::Sender<()>,
}

/// The plugins windows are asking about.
#[derive(Default)]
struct Asking {
    prompts: HashMap<String, Prompting>,
    /// The plugins each window's prompt was closed for without an answer:
    /// that window doesn't ask about them again until it's next activated.
    dismissed: HashSet<(String, WindowId)>,
}

impl Global for Asking {}

/// Asks in `window`, if it's active and asking about none, about the first
/// plugin waiting for a grant that no window is asking about and that it
/// wasn't dismissed for.
fn ask_in(window: &mut Window, cx: &mut App) {
    if !window.is_window_active() {
        return;
    }
    let open: Vec<WindowId> = cx
        .windows()
        .iter()
        .map(|handle| handle.window_id())
        .collect();
    let me = window.window_handle().window_id();
    let waiting = pending_plugin_grants(cx);
    let asking = cx.default_global::<Asking>();
    // A window that closed mid-prompt asks no more.
    asking
        .prompts
        .retain(|_, prompting| open.contains(&prompting.window));
    asking.dismissed.retain(|(_, window)| open.contains(window));
    if asking
        .prompts
        .values()
        .any(|prompting| prompting.window == me)
    {
        return;
    }
    let Some(pending) = waiting.into_iter().find(|pending| {
        !asking.prompts.contains_key(&pending.id)
            && !asking.dismissed.contains(&(pending.id.clone(), me))
    }) else {
        return;
    };
    show_in(window, pending, cx);
}

/// Plugin `id`'s request, if it waits for a grant and `window` can ask
/// about it now: no window asks about it, and `window` asks about no other.
pub(crate) fn grant_to_ask(id: &str, window: &Window, cx: &App) -> Option<PendingPluginGrant> {
    let me = window.window_handle().window_id();
    if let Some(asking) = cx.try_global::<Asking>() {
        let busy =
            (asking.prompts.iter()).any(|(asked, prompting)| asked == id || prompting.window == me);
        if busy {
            return None;
        }
    }
    pending_plugin_grants(cx)
        .into_iter()
        .find(|pending| pending.id == id)
}

/// Asks in `window` about `pending`, from [`grant_to_ask`], as the host's
/// prompt asks: even if it was dismissed in `window`.
pub(crate) fn ask_for_grant(window: &mut Window, pending: PendingPluginGrant, cx: &mut App) {
    let me = window.window_handle().window_id();
    let asking = cx.default_global::<Asking>();
    asking.dismissed.remove(&(pending.id.clone(), me));
    if asking.prompts.contains_key(&pending.id) {
        return;
    }
    show_in(window, pending, cx);
}

/// Shows the prompt about `pending` in `window`, recording its answer.
fn show_in(window: &mut Window, pending: PendingPluginGrant, cx: &mut App) {
    let me = window.window_handle().window_id();
    let asking = cx.default_global::<Asking>();
    let (cancel, cancelled) = oneshot::channel();
    asking.prompts.insert(
        pending.id.clone(),
        Prompting {
            window: me,
            shown: pending.clone(),
            _cancel: cancel,
        },
    );
    let answer = show_plugin_prompt(window, &pending, cx);
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let answer = match future::select(answer, cancelled).await {
            Either::Left((answer, _)) => answer,
            // Stopped: dropping the prompt's task stops it asking.
            Either::Right(_) => return,
        };
        cx.update(|cx| prompt_finished(handle, pending, answer, cx));
    })
    .detach();
}

/// `handle`'s prompt about `pending` was answered `answer`: recorded, then
/// the window asks about the next. Closed without an answer, it stays
/// pending, and that window doesn't ask about it again until it's next
/// activated.
pub(crate) fn prompt_finished(
    handle: AnyWindowHandle,
    pending: PendingPluginGrant,
    answer: PluginAnswer,
    cx: &mut App,
) {
    let me = handle.window_id();
    let asking = cx.default_global::<Asking>();
    let ours = asking
        .prompts
        .get(&pending.id)
        .is_some_and(|prompting| prompting.window == me && prompting.shown == pending);
    if !ours {
        return;
    }
    asking.prompts.remove(&pending.id);
    if answer == PluginAnswer::Pending {
        asking.dismissed.insert((pending.id.clone(), me));
        return;
    }
    answered(pending, answer, cx);
    handle.update(cx, |_, window, cx| ask_in(window, cx)).ok();
}

/// Stops the prompts showing a request that's no longer the plugin's
/// pending one: the preview went off, the plugin went, or it asks for
/// something else now.
fn invalidate_prompts(cx: &mut App) {
    let pending = pending_plugin_grants(cx);
    cx.default_global::<Asking>()
        .prompts
        .retain(|id, prompting| {
            pending
                .iter()
                .any(|current| current.id == *id && *current == prompting.shown)
        });
}

/// Records `answer` to `pending`, then decides the plugins again, if
/// `pending` is still the plugin's request with the preview on: an answer to
/// one that changed decides nothing.
fn answered(pending: PendingPluginGrant, answer: PluginAnswer, cx: &mut App) {
    if answer == PluginAnswer::Pending {
        return;
    }
    let Some(host) = cx.try_global::<PluginHost>() else {
        return;
    };
    let asks = |found: &Found| {
        found.id == pending.id
            && found.version == pending.version
            && (found.plugin.as_ref()).is_ok_and(|plugin| plugin.capabilities == pending.requested)
    };
    let current = host.preview
        && !host.held.contains_key(&pending.id)
        && host.found.iter().any(asks)
        && host
            .slots
            .get(&pending.id)
            .is_some_and(|slot| slot.pending.as_ref() == Some(&pending));
    if !current {
        log::debug!(
            "not recording an answer for plugin {}: its request changed",
            pending.id
        );
        return;
    }
    let Some(store) = host
        .dirs
        .as_ref()
        .map(|dirs| GrantStore::new(dirs.state.join(GRANTS_FILE)))
    else {
        return;
    };
    // Not asked about again while it's recorded.
    let host = cx.global_mut::<PluginHost>();
    host.answering.insert(pending.id.clone());
    if let Some(slot) = host.slots.get_mut(&pending.id) {
        slot.pending = None;
    }
    let id = pending.id.clone();
    let recorded = cx.background_spawn(async move {
        match answer {
            PluginAnswer::Allowed { accept_wildcards } => {
                grant_shown(&store, &pending, accept_wildcards, std::env::var_os("PATH")).map(drop)
            }
            PluginAnswer::Declined => match pending.background {
                Some((background, _)) => {
                    store.decline_with_background(&pending.id, &pending.requested, background)
                }
                None => store.decline(&pending.id, &pending.requested),
            }
            .map_err(|error| error.to_string()),
            PluginAnswer::Pending => Ok(()),
        }
    });
    cx.spawn(async move |cx| {
        let recorded = recorded.await;
        cx.update(|cx| {
            cx.global_mut::<PluginHost>().answering.remove(&id);
            if let Err(message) = recorded {
                log::error!("can't record the answer for plugin {id}: {message}");
                let logged = tr!(
                    "workbench-extensions-plugin-answer-unrecorded",
                    message = message.to_string()
                )
                .to_string();
                plugin_log::push(&id, log::Level::Error, logged, cx);
                if let Some(slot) = cx.global_mut::<PluginHost>().slots.get_mut(&id) {
                    slot.set_want(Want::Unload(PluginState::Stopped(PluginDiagnostic {
                        reason: StopReason::Grants,
                        message,
                    })));
                }
                drive(&id, cx);
                return;
            }
            evaluate(cx, false);
        });
    })
    .detach();
}

/// Grants what `pending` asked for, binding its programs to what they
/// resolve to on `path` now, if that is what the prompt showed. Resolving
/// differently since (a program replaced or moved while the prompt was up)
/// grants nothing, and the plugin is asked about again with the new
/// identities: `Ok(false)`.
fn grant_shown(
    store: &GrantStore,
    pending: &PendingPluginGrant,
    accept_wildcards: bool,
    path: Option<OsString>,
) -> Result<bool, String> {
    let programs = programs(&pending.requested, path)?;
    if programs != pending.programs {
        log::info!(
            "not granting plugin {}: its programs changed since the prompt",
            pending.id
        );
        return Ok(false);
    }
    store
        .grant(
            &pending.id,
            pending.version,
            &pending.requested,
            &programs,
            accept_wildcards,
        )
        .map_err(|error| error.to_string())?;
    // The limits the prompt named are accepted with the capabilities.
    if let Some((background, _)) = pending.background {
        store
            .accept_background(&pending.id, background)
            .map_err(|error| error.to_string())?;
    }
    Ok(true)
}

/// The programs `requested` names that resolve on `path` now, for the
/// prompt's warnings: one that doesn't is left out, not a reason to drop the rest.
fn resolved_programs(
    requested: &fe_command::Grants,
    path: &std::ffi::OsStr,
) -> Vec<ProgramIdentity> {
    requested
        .iter()
        .filter_map(|capability| match capability {
            Capability::ProcessSpawn(fe_command::capability::Target::Named(program)) => {
                resolve_program(program, path).ok()
            }
            _ => None,
        })
        .collect()
}

/// `PATH` as the environment has it, or this OS's system path when it is
/// unset.
fn search_path(path: Option<OsString>) -> OsString {
    path.unwrap_or_else(kiln::core::platform::system_path)
}

/// The programs `requested`'s `process.spawn:<program>` name, as found on
/// `path` now (the system path when that is unset): what a grant binds them to.
fn programs(
    requested: &fe_command::Grants,
    path: Option<OsString>,
) -> Result<Vec<kiln_plugin::grants::ProgramIdentity>, String> {
    use fe_command::capability::Target;
    let path_var = search_path(path);
    requested
        .iter()
        .filter_map(|capability| match capability {
            Capability::ProcessSpawn(Target::Named(program)) => Some(program),
            _ => None,
        })
        .map(|program| resolve_program(program, &path_var).map_err(|error| error.to_string()))
        .collect()
}

// The runner. kiln-plugin's runs its own world's components only; this is
// it for fe-plugin's world, whose editor imports a plugin may use.

/// A plugin loaded on this host: its own store on its own thread, every
/// call into it under its [`Limits`], as kiln-plugin's runner runs one. A
/// call that traps, overruns, runs out of memory or breaks protocol unloads
/// it with a [`Diagnostic`]; [`HostedPlugin::shutdown`] calls its
/// `shutdown` and stops its thread. Between calls, the thread delivers the
/// events in its [`Inbox`], one per call.
pub(crate) struct HostedPlugin {
    id: String,
    state: kiln_plugin::runner::PluginState,
    channel: Option<Channel>,
    thread: Option<JoinHandle<()>>,
    inbox: Inbox,
    /// Drops its waiting language-server requests, so shutdown isn't held by one.
    lsp: Option<fe_plugin::lsp::Unloader>,
    /// What its background jobs may use: its manifest's, then the user's
    /// `plugin_limits`, held to this computer's ceilings.
    pub(crate) background: BackgroundLimits,
    /// Its jobs, with the `jobs` capability: detached as it stops.
    pub(crate) jobs: Option<plugin_jobs::JobsLoad>,
    /// Wakes its thread for its panels' events: forgotten as it stops, as it
    /// holds the thread's channel open.
    panel_waker: Option<plugin_panel::Waker>,
}

/// The caller's ends of the plugin thread's channels.
struct Channel {
    calls: SyncSender<Work>,
    replies: Receiver<Result<Reply, Diagnostic>>,
}

/// What a plugin's thread is handed.
pub(crate) enum Work {
    /// A call, whose reply it sends back, with the run of a command it
    /// makes, if it is one [`dispatch`] makes.
    Call(Call, Option<ThisRun>),
    /// Events wait in its inbox.
    Events,
    /// Its jobs' ends wait for delivery to `job-finished`.
    Jobs,
    /// Its panels' events wait for delivery to `on-event`
    /// ([`plugin_panel::events`]).
    Panels,
    /// A call into its `language-handler`, or of an item's command, whose
    /// reply goes back on the channel it carries: none if it is no longer
    /// wanted when its turn comes.
    Language(Box<LanguageWork>),
}

/// A [`Work::Language`]: the call, whether it is still wanted, and where its
/// reply goes.
pub(crate) struct LanguageWork {
    call: fe_plugin::language::LanguageCall,
    wanted: fe_plugin::language::Wanted,
    reply: SyncSender<Result<Option<fe_plugin::language::LanguageReply>, Diagnostic>>,
}

impl HostedPlugin {
    /// Compiles `component` (through `cache`), links it against the editor
    /// world of `world`'s minor, and starts plugin `id` on its thread,
    /// calling its `init`. With the `jobs` capability it links the jobs
    /// world too, and is attached to `jobs`'s hub first, so `init` may
    /// start jobs, each run in a worker store of the same component. It
    /// refuses to when `ticker` can't enforce the call deadline, and stops
    /// before compiling, instantiating or `init` once `cancel` is set.
    #[allow(clippy::too_many_arguments)]
    fn load(
        engine: &PluginEngine,
        cache: Option<&ComponentCache>,
        component: &[u8],
        world: World,
        id: &str,
        grants: &fe_command::Grants,
        limits: Limits,
        host: fe_plugin::HostState,
        inbox: Inbox,
        deadline: CallDeadline,
        paint: Paint,
        workspace: &Workspace,
        record: Record,
        ticker: fn(&PluginEngine) -> Result<(), String>,
        cancel: Arc<AtomicBool>,
        jobs: Option<(
            plugin_jobs::JobsHub,
            BackgroundLimits,
            plugin_jobs::WorkerData,
        )>,
    ) -> Result<Self, LoadError> {
        ticker(engine).map_err(|message| LoadError::Thread {
            plugin: id.to_owned(),
            error: io::Error::other(message),
        })?;
        let cancelled = || LoadError::Unloaded(cancelled(id));
        if cancel.load(Ordering::Acquire) {
            return Err(cancelled());
        }
        if component.len() > limits.max_read_bytes {
            return Err(LoadError::TooLarge {
                plugin: id.to_owned(),
                bytes: component.len(),
                limit: limits.max_read_bytes,
            });
        }
        let invalid = |error: wasmtime::Error| LoadError::Invalid {
            plugin: id.to_owned(),
            message: format!("{error:#}"),
        };
        let unlinked = |error: wasmtime::Error| LoadError::Invalid {
            plugin: id.to_owned(),
            message: tr!(
                "workbench-extensions-plugin-unlinked",
                error = format!("{error:#}")
            )
            .into(),
        };
        let runs_jobs = world >= World::V1_1 && grants.allows(&Capability::Jobs);
        // A job's result is read in place, checked and charged before it is
        // copied: its strings must be UTF-8.
        if runs_jobs && !kiln_plugin::jobs::lifts_utf8(component) {
            return Err(LoadError::Invalid {
                plugin: id.to_owned(),
                message: kiln_plugin::jobs::NOT_UTF8.to_owned(),
            });
        }
        let component = match cache {
            Some(cache) => cache.load(engine.engine(), component),
            None => Component::new(engine.engine(), component),
        }
        .map_err(invalid)?;
        // The jobs interfaces link only with the `jobs` capability, so a
        // component importing them without it fails here.
        let pre = linker(engine, runs_jobs)
            .map_err(invalid)?
            .instantiate_pre(&component)
            .map_err(unlinked)?;
        fe_plugin::check(world, &pre).map_err(unlinked)?;
        if runs_jobs {
            fe_plugin::check_jobs(&pre).map_err(unlinked)?;
        }
        // A plugin with the `language` capability exports its handler: a
        // plugin without it needn't, so existing plugins keep loading.
        let runs_language = world >= World::V1_1 && grants.allows(&Capability::Language);
        if runs_language {
            fe_plugin::check_language(&pre).map_err(unlinked)?;
        }
        if cancel.load(Ordering::Acquire) {
            return Err(cancelled());
        }
        // Its workers are instances of this component, compiled once.
        let jobs = jobs.filter(|_| runs_jobs).map(|(hub, background, data)| {
            let workers = plugin_jobs::Workers {
                id: id.to_owned(),
                engine: engine.clone(),
                pre: pre.clone(),
                world,
                data,
            };
            hub.attach(id, grants, background, workers)
        });
        let detach = |jobs: &Option<plugin_jobs::JobsLoad>| {
            jobs.iter().for_each(plugin_jobs::JobsLoad::detach);
        };
        let data = Data {
            host,
            inbox: inbox.clone(),
            wasi: kiln_plugin::runner::wasi_context(grants, workspace),
            table: ResourceTable::new(),
            limiter: StoreLimiter::new(&limits),
            deadline: None,
            call_deadline: deadline,
            timed_out: false,
            paint,
            painted: false,
            imported: false,
            worker: None,
            jobs: jobs.clone(),
        };
        let guest = Guest {
            id: id.to_owned(),
            world,
            runs_language,
            limits,
            store: Store::new(engine.engine(), data),
            record,
            cancel,
        };
        let (started, start) = mpsc::sync_channel(1);
        let (calls, received) = mpsc::sync_channel(1);
        let (reply, replies) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name(thread_name(id))
            .spawn(move || guest.run(&pre, &started, &received, &reply))
            .map_err(|error| {
                detach(&jobs);
                LoadError::Thread {
                    plugin: id.to_owned(),
                    error,
                }
            })?;
        let started = start.recv().unwrap_or_else(|_| {
            Err(LoadError::Unloaded(Diagnostic {
                plugin: id.to_owned(),
                reason: Reason::Trap,
                message: tr!("workbench-extensions-plugin-thread-stopped-loading").into(),
            }))
        });
        if let Err(error) = started {
            detach(&jobs);
            drop(thread.join());
            inbox.close();
            return Err(error);
        }
        inbox.set_wake(calls.clone());
        // Each event a panel queues wakes the thread; one queued before
        // the wake was set goes now.
        let wake = calls.clone();
        let panel_waker =
            plugin_panel::events().wake_with(id, move || drop(wake.try_send(Work::Panels)));
        drop(calls.try_send(Work::Panels));
        if let Some(jobs) = &jobs {
            jobs.set_wake(calls.clone());
            // A job `init` started may have ended before there was a wake.
            drop(calls.try_send(Work::Jobs));
        }
        Ok(Self {
            id: id.to_owned(),
            state: kiln_plugin::runner::PluginState::Running,
            channel: Some(Channel { calls, replies }),
            thread: Some(thread),
            inbox,
            lsp: None,
            background: BackgroundLimits::default(),
            jobs,
            panel_waker: Some(panel_waker),
        })
    }

    /// Forgets its panels' waker, which holds its thread's channel open.
    fn unwake_panels(&mut self) {
        if let Some(waker) = self.panel_waker.take() {
            plugin_panel::events().unwake(&self.id, &waker);
        }
    }

    pub(crate) fn state(&self) -> &kiln_plugin::runner::PluginState {
        &self.state
    }

    /// Runs `call` on the plugin's thread. One that fails unloads it first,
    /// and tells the host it stopped ([`Inbox::stop`]).
    fn call(&mut self, call: Call) -> Result<Reply, CallError> {
        // The run this thread makes, if this is its call.
        let this_run = match &call {
            Call::RunCommand { .. } => UserRunGuard::take(),
            Call::HandleEvents(_) => None,
        };
        let Some(channel) = &self.channel else {
            return Err(CallError::Unloaded);
        };
        let replied = match channel.calls.send(Work::Call(call, this_run)) {
            Ok(()) => channel.replies.recv().ok(),
            Err(_) => None,
        };
        let replied = replied.unwrap_or_else(|| {
            Err(Diagnostic {
                plugin: self.id.clone(),
                reason: Reason::Trap,
                message: tr!("workbench-extensions-plugin-thread-stopped").into(),
            })
        });
        replied.map_err(|diagnostic| self.failed(diagnostic))
    }

    /// Runs `call` on the plugin's `language-handler` (or its command), on
    /// its thread, unless `wanted` no longer holds when its turn comes there:
    /// then `None`. One that fails unloads it, as [`Self::call`] does.
    fn call_language(
        &mut self,
        call: fe_plugin::language::LanguageCall,
        wanted: &fe_plugin::language::Wanted,
    ) -> Result<Option<fe_plugin::language::LanguageReply>, CallError> {
        let Some(channel) = &self.channel else {
            return Err(CallError::Unloaded);
        };
        let (reply, replies) = mpsc::sync_channel(1);
        let work = LanguageWork {
            call,
            wanted: wanted.clone(),
            reply,
        };
        let replied = match channel.calls.send(Work::Language(Box::new(work))) {
            Ok(()) => replies.recv().ok(),
            Err(_) => None,
        };
        let replied = replied.unwrap_or_else(|| {
            Err(Diagnostic {
                plugin: self.id.clone(),
                reason: Reason::Trap,
                message: tr!("workbench-extensions-plugin-thread-stopped").into(),
            })
        });
        replied.map_err(|diagnostic| self.failed(diagnostic))
    }

    /// Unloads the plugin, whose call failed for `diagnostic`.
    fn failed(&mut self, diagnostic: Diagnostic) -> CallError {
        log::warn!("{diagnostic}");
        // Its jobs go with it.
        if let Some(jobs) = &self.jobs {
            jobs.detach();
        }
        // The host is told whoever called, a command, a formatter or a
        // language provider, and even once the caller stopped waiting: it
        // stops the load.
        self.inbox.stop(diagnostic.clone());
        self.unwake_panels();
        self.channel = None;
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
        self.state = kiln_plugin::runner::PluginState::Unloaded(diagnostic.clone());
        CallError::Failed(diagnostic)
    }

    /// Calls the plugin's `shutdown` and stops its thread; later calls run
    /// nothing.
    fn shutdown(&mut self) {
        // Closing the channel, the inbox's end too, tells the thread to
        // shut the plugin down.
        if let Some(lsp) = &self.lsp {
            lsp.unload();
        }
        if let Some(jobs) = &self.jobs {
            jobs.detach();
        }
        self.inbox.close();
        self.unwake_panels();
        self.channel = None;
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

impl CallPlugin for HostedPlugin {
    fn call(&mut self, call: Call) -> Result<Reply, CallError> {
        HostedPlugin::call(self, call)
    }
}

/// A plugin's handle for its formatters, given them before the plugin is
/// made: it calls the plugin once [`set`](Self::set), and holds it weakly,
/// so the formatters keep nothing of a load that ended. Clones share it.
#[derive(Clone, Default)]
struct LateHandle(Arc<OnceLock<Weak<Mutex<HostedPlugin>>>>);

impl LateHandle {
    fn set(&self, plugin: &Arc<Mutex<HostedPlugin>>) {
        drop(self.0.set(Arc::downgrade(plugin)));
    }

    fn handle(&self) -> kiln_plugin::commands::PluginHandle {
        Arc::new(Mutex::new(self.clone()))
    }
}

impl fe_plugin::language::LanguagePlugin for LateHandle {
    fn call_language(
        &mut self,
        call: fe_plugin::language::LanguageCall,
        wanted: &fe_plugin::language::Wanted,
    ) -> Result<Option<fe_plugin::language::LanguageReply>, CallError> {
        match self.0.get().map(Weak::upgrade) {
            Some(Some(plugin)) => {
                let mut plugin = lock(&plugin);
                // It may have waited for the plugin behind another call.
                if !wanted() {
                    return Ok(None);
                }
                plugin.call_language(call, wanted)
            }
            Some(None) => Err(CallError::Unloaded),
            // Asked while its `init` runs: a failure of the one request.
            None => Ok(Some(call.refused(bindings::Error::Failed(
                tr!("workbench-extensions-plugin-still-loading").into(),
            )))),
        }
    }
}

impl CallPlugin for LateHandle {
    fn call(&mut self, call: Call) -> Result<Reply, CallError> {
        match self.0.get().map(Weak::upgrade) {
            Some(Some(plugin)) => lock(&plugin).call(call),
            Some(None) => Err(CallError::Unloaded),
            // Asked while its `init` runs: a failure of the one request, not
            // an unload of the plugin.
            None => Ok(Reply::RunCommand(Err(bindings::Error::Failed(
                tr!("workbench-extensions-plugin-still-loading").into(),
            )))),
        }
    }
}

impl Drop for HostedPlugin {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The editor world's imports and WASI's, against [`Data`], and, for a
/// plugin that `runs_jobs`, the jobs world's ([`plugin_jobs::link`]). Each
/// notes that the store entered an import, for a worker's slice.
fn linker(engine: &PluginEngine, runs_jobs: bool) -> wasmtime::Result<Linker<Data>> {
    use fe_plugin::fastedit::editor::{
        buffer, decorations, diagnostics, formatting, language, lsp, navigation, panels, status,
    };
    let mut linker = Linker::<Data>::new(engine.engine());
    wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
    bindings::add_to_linker(&mut linker, |data| {
        data.imported = true;
        &mut data.host.kiln
    })?;
    // `child.write` lifts its bytes lazily, as kiln-plugin's runner has it: only what the
    // program's stdin takes is copied out of the guest, never the whole list it passes.
    kiln_plugin::process_stream::add_to_linker(&mut linker, |data| {
        data.imported = true;
        &mut data.host.kiln
    })?;
    buffer::add_to_linker::<_, HasSelf<fe_plugin::HostState>>(&mut linker, imported)?;
    // A call that reaches the decorations or the status items repaints
    // them once it returns.
    decorations::add_to_linker::<_, HasSelf<fe_plugin::HostState>>(&mut linker, |data| {
        data.painted = true;
        imported(data)
    })?;
    diagnostics::add_to_linker::<_, HasSelf<fe_plugin::HostState>>(&mut linker, imported)?;
    formatting::add_to_linker::<_, HasSelf<fe_plugin::HostState>>(&mut linker, imported)?;
    language::add_to_linker::<_, HasSelf<fe_plugin::HostState>>(&mut linker, imported)?;
    lsp::add_to_linker::<_, HasSelf<fe_plugin::HostState>>(&mut linker, imported)?;
    navigation::add_to_linker::<_, HasSelf<fe_plugin::HostState>>(&mut linker, imported)?;
    // The panels the docks draw, which a panel polls: nothing to repaint.
    panels::add_to_linker::<_, HasSelf<fe_plugin::HostState>>(&mut linker, imported)?;
    status::add_to_linker::<_, HasSelf<fe_plugin::HostState>>(&mut linker, |data| {
        data.painted = true;
        imported(data)
    })?;
    if runs_jobs {
        plugin_jobs::link(&mut linker)?;
    }
    // kiln-plugin's `subscribe` can't reach the plugin's queue: this host's
    // can, in its store. It replaces the one `add_to_linker` defined, by its
    // name: every minor's plugins reach that one. A worker store has no
    // queue: it subscribes to nothing.
    linker.allow_shadowing(true);
    linker
        .instance(&World::CURRENT.interface("events"))?
        .func_wrap(
            "subscribe",
            |mut store: StoreContextMut<'_, Data>, (kinds,): (EventKinds,)| {
                let data = store.data_mut();
                data.imported = true;
                if data.worker.is_some() {
                    return Ok((Err(not_in_a_job()),));
                }
                data.inbox.subscribe(kinds);
                Ok((Ok::<(), bindings::Error>(()),))
            },
        )?;
    // A worker store registers no formatter.
    linker
        .instance(&fe_plugin_interface("formatting"))?
        .func_wrap(
            "register",
            |mut store: StoreContextMut<'_, Data>, (languages, command): (Vec<String>, String)| {
                let data = store.data_mut();
                data.imported = true;
                if data.worker.is_some() {
                    return Ok((Err(not_in_a_job()),));
                }
                Ok((formatting::Host::register(
                    &mut data.host,
                    languages,
                    command,
                ),))
            },
        )?;
    linker.allow_shadowing(false);
    compat::link(&mut linker)?;
    Ok(linker)
}

/// The editor's state a store's import runs against, noted as entered.
fn imported(data: &mut Data) -> &mut fe_plugin::HostState {
    data.imported = true;
    &mut data.host
}

/// What an import that registers something answers in a worker store.
fn not_in_a_job() -> bindings::Error {
    bindings::Error::Denied(kiln_plugin::jobs::NOT_IN_A_JOB.to_owned())
}

/// fe-plugin's `interface` of the current editor world, as the linker
/// names it.
fn fe_plugin_interface(interface: &str) -> String {
    ["fastedit:editor/", interface, "@1.1.0"].concat()
}

/// A plugin's store data: its interactive store's, or a worker store's.
pub(crate) struct Data {
    host: fe_plugin::HostState,
    /// Its events, which `subscribe` subscribes it to.
    inbox: Inbox,
    wasi: WasiCtx,
    table: ResourceTable,
    limiter: StoreLimiter,
    /// When the running call must end.
    deadline: Option<Instant>,
    /// The same, for the buffers' imports, which wait on the main thread.
    call_deadline: CallDeadline,
    /// Whether the epoch stopped the running call at its deadline.
    timed_out: bool,
    /// What the plugin's decorations and status items are drawn from.
    paint: Paint,
    /// Whether the running call reached them.
    painted: bool,
    /// Whether an import was entered since the store last entered the
    /// host: wasmtime enters the host for its own calls as well, which
    /// renew no worker's slice.
    imported: bool,
    /// In a worker store, the job it runs.
    worker: Option<plugin_jobs::Worker>,
    /// In the interactive store of a plugin with the `jobs` capability, its
    /// jobs.
    jobs: Option<plugin_jobs::JobsLoad>,
}

impl WasiView for Data {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        self.imported = true;
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

/// The world's exports, called async so a WASI import that waits is
/// cancelled at the deadline.
struct Exports {
    init: TypedFunc<(), (Result<(), bindings::Error>,)>,
    shutdown: TypedFunc<(), ()>,
    run_command: TypedFunc<(String, String), (Result<(), bindings::Error>,)>,
    handle_events: TypedFunc<(Vec<Event>,), ()>,
    /// With the `jobs` capability.
    job_finished: Option<TypedFunc<(plugin_jobs::JobId, kiln_plugin::jobs::JobState), ()>>,
    /// `fastedit:editor/panel-handler`'s, for a plugin that exports it: a
    /// plugin that shows no panels needn't.
    on_event: Option<TypedFunc<(String, WirePanelEvent), ()>>,
    /// `fastedit:editor/language-handler`'s, with the `language` capability.
    language: Option<LanguageExports>,
}

/// `fastedit:editor/language-handler`'s exports.
struct LanguageExports {
    complete: LanguageFunc<(String, language::At, Option<String>), language::CompletionList>,
    resolve: LanguageFunc<(String, language::CompletionItem), language::CompletionItem>,
    hover: LanguageFunc<(String, language::At), Option<language::HoverText>>,
    signature_help:
        LanguageFunc<(String, language::At, Option<String>), Option<language::Signatures>>,
    locations:
        LanguageFunc<(String, language::LocationKind, language::At), Vec<language::Location>>,
    document_symbols: LanguageFunc<(String, u64, u64), Vec<language::Symbol>>,
    workspace_symbols: LanguageFunc<(String, String, String), Vec<language::WorkspaceSymbol>>,
    code_actions: LanguageFunc<CodeActionsAsked, Vec<language::CodeAction>>,
    resolve_code_action: LanguageFunc<(String, language::CodeAction), language::CodeAction>,
    inlay_hints: LanguageFunc<(String, u64, u64, WireRange), Vec<language::InlayHint>>,
    resolve_inlay_hint: LanguageFunc<(String, language::InlayHint), language::InlayHint>,
}

/// A range on the wire.
type WireRange = kiln_plugin::bindings::kiln::extension::types::Range;

/// `code-actions`' arguments: provider, buffer, version, range and the diagnostics there.
type CodeActionsAsked = (
    String,
    u64,
    u64,
    WireRange,
    Vec<fe_plugin::language::Diagnostic>,
);

/// A `language-handler` export taking `P` and answering `R` or an error.
type LanguageFunc<P, R> = TypedFunc<P, (Result<R, bindings::Error>,)>;

/// `fastedit:editor/panel-handler`'s `panel-event`, as the plugin is handed
/// it: [`PanelEvent`] in the WIT's shape.
#[derive(ComponentType, Lower, Clone, Debug)]
#[component(variant)]
enum WirePanelEvent {
    #[component(name = "activated")]
    Activated(String),
    #[component(name = "toggled")]
    Toggled((String, bool)),
    #[component(name = "input")]
    Input((String, String)),
    #[component(name = "submitted")]
    Submitted((String, String)),
    #[component(name = "selected")]
    Selected((String, Vec<String>)),
    #[component(name = "expanded")]
    Expanded((String, bool)),
    #[component(name = "shown")]
    Shown,
    #[component(name = "hidden")]
    Hidden,
    /// T2005's realtime cases, which realtime panels send (T2007).
    #[component(name = "key")]
    Key(WireKeyEvent),
    #[component(name = "tick")]
    Tick(u32),
}

/// `panel-handler`'s `key-event`, for [`WirePanelEvent::Key`].
#[derive(Clone, Debug, ComponentType, Lower)]
#[component(record)]
struct WireKeyEvent {
    key: String,
    shift: bool,
    ctrl: bool,
    alt: bool,
    secondary: bool,
}

impl From<PanelEvent> for WirePanelEvent {
    fn from(event: PanelEvent) -> Self {
        match event {
            PanelEvent::Activated(id) => Self::Activated(id),
            PanelEvent::Toggled(id, on) => Self::Toggled((id, on)),
            PanelEvent::Input(id, text) => Self::Input((id, text)),
            PanelEvent::Submitted(id, text) => Self::Submitted((id, text)),
            PanelEvent::Selected(id, rows) => Self::Selected((id, rows)),
            PanelEvent::Expanded(id, expanded) => Self::Expanded((id, expanded)),
            PanelEvent::Shown => Self::Shown,
            PanelEvent::Hidden => Self::Hidden,
            PanelEvent::Key(key) => Self::Key(WireKeyEvent {
                key: key.key,
                shift: key.shift,
                ctrl: key.ctrl,
                alt: key.alt,
                secondary: key.secondary,
            }),
            PanelEvent::Tick(ms) => Self::Tick(ms),
        }
    }
}

impl Exports {
    /// `instance`'s exports, named as `world` names them; `job-finished`
    /// too for a plugin that `runs_jobs`.
    fn new(
        store: &mut Store<Data>,
        instance: &Instance,
        world: World,
        runs_jobs: bool,
        runs_language: bool,
    ) -> wasmtime::Result<Self> {
        let mut export = |interface: &str, name: &str| {
            instance
                .get_export_index(&mut *store, None, interface)
                .and_then(|interface| {
                    instance.get_export_index(&mut *store, Some(&interface), name)
                })
                .ok_or_else(|| {
                    let export = tr!(
                        "workbench-extensions-plugin-no-export",
                        interface = interface,
                        name = name
                    );
                    wasmtime::format_err!("{}", export)
                })
        };
        let run_command = export(&world.interface("command-handler"), "run-command")?;
        let handle_events = export(&world.interface("event-handler"), "handle-events")?;
        let job_finished = match runs_jobs {
            true => Some(export(&world.interface("job-handler"), "job-finished")?),
            false => None,
        };
        let language = match runs_language {
            true => {
                let handler = fe_plugin_interface("language-handler");
                Some([
                    export(&handler, "complete")?,
                    export(&handler, "resolve-completion")?,
                    export(&handler, "hover")?,
                    export(&handler, "signature-help")?,
                    export(&handler, "locations")?,
                    export(&handler, "document-symbols")?,
                    export(&handler, "workspace-symbols")?,
                    export(&handler, "code-actions")?,
                    export(&handler, "resolve-code-action")?,
                    export(&handler, "inlay-hints")?,
                    export(&handler, "resolve-inlay-hint")?,
                ])
            }
            false => None,
        };
        // Optional: looked up, not required.
        let panel_handler = format!(
            verbatim!("fastedit:editor/panel-handler@{}"),
            world.package_version()
        );
        let on_event = instance
            .get_export_index(&mut *store, None, &panel_handler)
            .and_then(|interface| {
                instance.get_export_index(&mut *store, Some(&interface), "on-event")
            });
        Ok(Self {
            on_event: on_event
                .map(|at| instance.get_typed_func(&mut *store, at))
                .transpose()?,
            init: instance.get_typed_func(&mut *store, "init")?,
            shutdown: instance.get_typed_func(&mut *store, "shutdown")?,
            run_command: instance.get_typed_func(&mut *store, run_command)?,
            handle_events: instance.get_typed_func(&mut *store, handle_events)?,
            job_finished: job_finished
                .map(|at| instance.get_typed_func(&mut *store, at))
                .transpose()?,
            language: match language {
                Some(
                    [
                        complete,
                        resolve,
                        hover,
                        signature_help,
                        locations,
                        document_symbols,
                        workspace_symbols,
                        code_actions,
                        resolve_code_action,
                        inlay_hints,
                        resolve_inlay_hint,
                    ],
                ) => Some(LanguageExports {
                    complete: instance.get_typed_func(&mut *store, complete)?,
                    resolve: instance.get_typed_func(&mut *store, resolve)?,
                    hover: instance.get_typed_func(&mut *store, hover)?,
                    signature_help: instance.get_typed_func(&mut *store, signature_help)?,
                    locations: instance.get_typed_func(&mut *store, locations)?,
                    document_symbols: instance.get_typed_func(&mut *store, document_symbols)?,
                    workspace_symbols: instance.get_typed_func(&mut *store, workspace_symbols)?,
                    code_actions: instance.get_typed_func(&mut *store, code_actions)?,
                    resolve_code_action: instance
                        .get_typed_func(&mut *store, resolve_code_action)?,
                    inlay_hints: instance.get_typed_func(&mut *store, inlay_hints)?,
                    resolve_inlay_hint: instance.get_typed_func(&mut *store, resolve_inlay_hint)?,
                }),
                None => None,
            },
        })
    }
}

/// How far [`Guest::deliver`] got.
enum Delivered {
    /// None waits.
    All,
    /// This was handed in first.
    Until(Work),
    /// The plugin is being shut down.
    Closed,
    /// A call failed, unloading the plugin.
    Failed,
}

/// How many job ends a plugin's thread hands `job-finished` before it looks
/// for calls and events again: a chain of jobs that end as fast as they are
/// started doesn't hold them up.
const DELIVERED_PER_BATCH: usize = 8;

/// The plugin thread's side.
struct Guest {
    id: String,
    /// The world it runs against.
    world: World,
    /// Whether it has the `language` capability, so exports `language-handler`.
    runs_language: bool,
    limits: Limits,
    store: Store<Data>,
    record: Record,
    /// Set, the load stops before instantiating or `init`.
    cancel: Arc<AtomicBool>,
}

impl Guest {
    /// Instantiates the component and calls `init`, telling `started`, then
    /// runs each call, and delivers the events waiting after each, until
    /// one fails or the channel closes, when it calls `shutdown`.
    fn run(
        mut self,
        pre: &InstancePre<Data>,
        started: &SyncSender<Result<(), LoadError>>,
        calls: &Receiver<Work>,
        replies: &SyncSender<Result<Reply, Diagnostic>>,
    ) {
        let exports = match self.start(pre) {
            Ok(exports) => exports,
            Err(error) => {
                drop(started.send(Err(error)));
                return;
            }
        };
        self.record.push(format!("init {}", self.id));
        if started.send(Ok(())).is_err() {
            return;
        }
        let mut next = None;
        // Job ends, and panel events, the last batch left undelivered.
        let mut jobs_left = false;
        let mut panels_left = false;
        loop {
            let work = match next.take() {
                Some(work) => work,
                // A call or an event waiting goes before the rest of them.
                None if jobs_left || panels_left => match calls.try_recv() {
                    Ok(work) => work,
                    Err(TryRecvError::Empty) => Work::Jobs,
                    Err(TryRecvError::Disconnected) => break,
                },
                None => match calls.recv() {
                    Ok(work) => work,
                    Err(_) => break,
                },
            };
            match work {
                Work::Call(call, this_run) => {
                    let reply = self.call(&exports, call, this_run);
                    let failed = reply.is_err();
                    if replies.send(reply).is_err() || failed {
                        return;
                    }
                }
                Work::Language(work) => {
                    let LanguageWork {
                        call,
                        wanted,
                        reply,
                    } = *work;
                    // Its turn may have come after other calls and events: it
                    // runs only if it is still wanted now.
                    let replied = match wanted() {
                        true => self.call_language(&exports, call).map(Some),
                        false => Ok(None),
                    };
                    let failed = replied.is_err();
                    drop(reply.send(replied));
                    if failed {
                        return;
                    }
                }
                Work::Events | Work::Jobs | Work::Panels => {}
            }
            if self.deliver_jobs(&exports).is_err() {
                return;
            }
            match self.deliver(&exports, calls) {
                Delivered::All => {}
                Delivered::Until(work) => next = Some(work),
                Delivered::Closed => break,
                Delivered::Failed => return,
            }
            // A wake for them may have come in among the events.
            match self.deliver_jobs(&exports) {
                Ok(left) => jobs_left = left,
                Err(()) => return,
            }
            match self.deliver_panels(&exports) {
                Ok(left) => panels_left = left,
                Err(()) => return,
            }
        }
        if let Err(diagnostic) =
            self.guarded(async |store| exports.shutdown.call_async(store, ()).await)
        {
            log::warn!("{diagnostic}");
            let failed = PluginDiagnostic::from(diagnostic);
            let message = tr!(
                "workbench-extensions-plugin-shutdown-failed",
                diagnostic = failed.to_string()
            )
            .to_string();
            self.record.logs.push(&self.id, log::Level::Error, message);
        }
        self.record.push(format!("shutdown {}", self.id));
    }

    fn call(
        &mut self,
        exports: &Exports,
        call: Call,
        this_run: Option<ThisRun>,
    ) -> Result<Reply, Diagnostic> {
        // The one call that may reveal a panel: the run of this command,
        // handed the ticket the host took for it ([`dispatch`]). If it is a
        // user's act, it may open a place too.
        let command = match &call {
            Call::RunCommand { id, args } => Some((id.clone(), args.clone())),
            Call::HandleEvents(_) => None,
        };
        if let Some((id, args)) = &command {
            let host = &mut self.store.data_mut().host;
            let ticket = this_run.as_ref().map(|run| run.ticket);
            host.panels.begin_command(ticket, id, args);
            if let Some(act) = this_run.as_ref().and_then(|run| run.act.as_ref()) {
                host.navigation.begin_user_action(act);
            }
        }
        let replied = self.guarded(async |store| match call {
            Call::RunCommand { id, args } => exports
                .run_command
                .call_async(store, (id, args))
                .await
                .map(|(result,)| Reply::RunCommand(result)),
            Call::HandleEvents(events) => exports
                .handle_events
                .call_async(store, (events,))
                .await
                .map(|()| Reply::HandleEvents),
        });
        if command.is_some() {
            let host = &mut self.store.data_mut().host;
            host.panels.end_command();
            host.navigation.end_user_action();
        }
        replied
    }

    /// Runs `call` on the plugin's `language-handler`. A plugin without
    /// one is answered `unimplemented`, and stays loaded.
    fn call_language(
        &mut self,
        exports: &Exports,
        call: fe_plugin::language::LanguageCall,
    ) -> Result<fe_plugin::language::LanguageReply, Diagnostic> {
        use fe_plugin::language::{LanguageCall, LanguageReply};
        if let LanguageCall::RunCommand { id } = call {
            let call = Call::RunCommand {
                id,
                args: "{}".to_owned(),
            };
            return match self.call(exports, call, None)? {
                Reply::RunCommand(ran) => Ok(LanguageReply::RunCommand(ran)),
                other => unreachable!("a command answered {other:?}"),
            };
        }
        let Some(language) = &exports.language else {
            let handler = fe_plugin_interface("language-handler");
            return Ok(call.refused(bindings::Error::Unimplemented(handler)));
        };
        self.guarded(async |store| match call {
            LanguageCall::Complete {
                provider,
                at,
                trigger,
            } => (language.complete)
                .call_async(store, (provider, at, trigger))
                .await
                .map(|(answer,)| LanguageReply::Complete(answer)),
            LanguageCall::Resolve { provider, item } => (language.resolve)
                .call_async(store, (provider, *item))
                .await
                .map(|(answer,)| LanguageReply::Resolve(answer.map(Box::new))),
            LanguageCall::Hover { provider, at } => (language.hover)
                .call_async(store, (provider, at))
                .await
                .map(|(answer,)| LanguageReply::Hover(answer)),
            LanguageCall::SignatureHelp {
                provider,
                at,
                trigger,
            } => (language.signature_help)
                .call_async(store, (provider, at, trigger))
                .await
                .map(|(answer,)| LanguageReply::SignatureHelp(answer)),
            LanguageCall::Locations { provider, kind, at } => (language.locations)
                .call_async(store, (provider, kind, at))
                .await
                .map(|(answer,)| LanguageReply::Locations(answer)),
            LanguageCall::DocumentSymbols {
                provider,
                buffer,
                version,
            } => (language.document_symbols)
                .call_async(store, (provider, buffer, version))
                .await
                .map(|(answer,)| LanguageReply::DocumentSymbols(answer)),
            LanguageCall::WorkspaceSymbols {
                provider,
                root,
                query,
            } => (language.workspace_symbols)
                .call_async(store, (provider, root, query))
                .await
                .map(|(answer,)| LanguageReply::WorkspaceSymbols(answer)),
            LanguageCall::CodeActions {
                provider,
                buffer,
                version,
                range,
                diagnostics,
            } => (language.code_actions)
                .call_async(store, (provider, buffer, version, range, diagnostics))
                .await
                .map(|(answer,)| LanguageReply::CodeActions(answer)),
            LanguageCall::ResolveCodeAction { provider, action } => (language.resolve_code_action)
                .call_async(store, (provider, *action))
                .await
                .map(|(answer,)| LanguageReply::ResolveCodeAction(answer.map(Box::new))),
            LanguageCall::InlayHints {
                provider,
                buffer,
                version,
                range,
            } => (language.inlay_hints)
                .call_async(store, (provider, buffer, version, range))
                .await
                .map(|(answer,)| LanguageReply::InlayHints(answer)),
            LanguageCall::ResolveInlayHint { provider, hint } => (language.resolve_inlay_hint)
                .call_async(store, (provider, *hint))
                .await
                .map(|(answer,)| LanguageReply::ResolveInlayHint(answer.map(Box::new))),
            LanguageCall::RunCommand { .. } => unreachable!("run above"),
        })
    }

    /// Delivers the events waiting in the inbox, one per call, until none
    /// waits or a call is handed in. One whose call fails unloads the
    /// plugin, the host told why.
    fn deliver(&mut self, exports: &Exports, calls: &Receiver<Work>) -> Delivered {
        let inbox = self.store.data().inbox.clone();
        while let Some(event) = inbox.pop() {
            let call = Call::HandleEvents(vec![event.clone()]);
            if let Err(diagnostic) = self.call(exports, call, None) {
                log::warn!("{diagnostic}");
                inbox.stop(diagnostic);
                return Delivered::Failed;
            }
            #[cfg(test)]
            inbox.delivered(event);
            match calls.try_recv() {
                Ok(work @ (Work::Call(..) | Work::Language(..))) => {
                    return Delivered::Until(work);
                }
                Ok(Work::Events | Work::Jobs | Work::Panels) | Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return Delivered::Closed,
            }
        }
        Delivered::All
    }

    /// Hands the plugin's jobs that ended to its `job-finished`, one per
    /// call, in the order they ended, at most [`DELIVERED_PER_BATCH`]: true
    /// if more may wait, which go after the calls and events waiting. One
    /// whose call fails unloads the plugin, the host told why: an error then.
    fn deliver_jobs(&mut self, exports: &Exports) -> Result<bool, ()> {
        let (Some(jobs), Some(finished)) = (self.store.data().jobs.clone(), &exports.job_finished)
        else {
            return Ok(false);
        };
        for _ in 0..DELIVERED_PER_BATCH {
            let Some((job, ended)) = jobs.take_ended() else {
                return Ok(false);
            };
            let state = ended.into_state();
            let delivered =
                self.guarded(async |store| finished.call_async(store, (job, state)).await);
            if let Err(diagnostic) = delivered {
                log::warn!("{diagnostic}");
                jobs.detach();
                self.store.data().inbox.stop(diagnostic);
                return Err(());
            }
        }
        // Perhaps more: a `job-finished` may start jobs that end while it runs.
        Ok(true)
    }

    /// Hands the plugin its panels' events to `on-event`, one per call,
    /// oldest first, at most [`DELIVERED_PER_BATCH`]: true if more wait,
    /// which go after the calls and events waiting. Without the export they
    /// stay queued, the oldest dropped past the cap and counted. One whose
    /// call fails unloads the plugin, the host told why: an error then.
    fn deliver_panels(&mut self, exports: &Exports) -> Result<bool, ()> {
        let Some(on_event) = &exports.on_event else {
            return Ok(false);
        };
        let queued = plugin_panel::events().take_acting(&self.id, DELIVERED_PER_BATCH);
        for (QueuedEvent { panel, event }, act) in queued {
            // A tick's runtime hears when its call is back, however it
            // ended: until then the panel's next tick is dropped, so ticks
            // never overlap. One past its deadline unloads the plugin, as
            // any call does.
            let tick = matches!(event, PanelEvent::Tick(_)).then(|| event.clone());
            // A tick whose panel stopped ticking since (it lost focus or was
            // hidden) doesn't go, though it was taken.
            if tick.is_some() && !plugin_panel::events().tick_is_current(&self.id, &panel) {
                continue;
            }
            // A row or button the user opened, or text they submitted: the
            // call may open one place (`navigation.open`), unless the act's
            // other call, a button's command, has.
            if matches!(event, PanelEvent::Activated(_) | PanelEvent::Submitted(..)) {
                let act = act.unwrap_or_default();
                self.store
                    .data_mut()
                    .host
                    .navigation
                    .begin_user_action(&act);
            }
            let event = WirePanelEvent::from(event);
            let delivered = self.guarded(async |store| {
                on_event
                    .call_async(store, (panel.clone(), event.clone()))
                    .await
            });
            self.store.data_mut().host.navigation.end_user_action();
            if let Some(tick) = tick {
                plugin_panel::events().delivered(&self.id, &panel, &tick);
            }
            if let Err(diagnostic) = delivered {
                log::warn!("{diagnostic}");
                self.store.data().inbox.stop(diagnostic);
                return Err(());
            }
        }
        Ok(plugin_panel::events().queued(&self.id) > 0)
    }

    fn start(&mut self, pre: &InstancePre<Data>) -> Result<Exports, LoadError> {
        self.store.limiter(|data| &mut data.limiter);
        self.store.epoch_deadline_callback(|mut store| {
            let data = store.data_mut();
            // The call's deadline doesn't count the time its program runs took.
            let deadline = data.host.kiln.program_runs.extend(data.deadline);
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                data.timed_out = true;
                return Ok(UpdateDeadline::Interrupt);
            }
            Ok(UpdateDeadline::Continue(1))
        });
        let cancelled = |guest: &Self| {
            let cancelled = guest.cancel.load(Ordering::Acquire);
            cancelled.then(|| LoadError::Unloaded(self::cancelled(&guest.id)))
        };
        if let Some(cancelled) = cancelled(self) {
            return Err(cancelled);
        }
        let instance = self
            .guarded(async |store| pre.instantiate_async(store).await)
            .map_err(LoadError::Unloaded)?;
        let runs_jobs = self.store.data().jobs.is_some();
        let exports = Exports::new(
            &mut self.store,
            &instance,
            self.world,
            runs_jobs,
            self.runs_language,
        )
        .map_err(|error| {
            LoadError::Unloaded(self.diagnosis(Reason::Protocol, format!("{error:?}")))
        })?;
        if let Some(cancelled) = cancelled(self) {
            return Err(cancelled);
        }
        self.store.data_mut().host.kiln.commands.begin_init();
        let (initialized,) = self
            .guarded(async |store| exports.init.call_async(store, ()).await)
            .map_err(LoadError::Unloaded)?;
        initialized.map_err(|error| LoadError::Init {
            plugin: self.id.clone(),
            error,
        })?;
        self.store.data_mut().host.kiln.commands.end_init();
        Ok(exports)
    }

    /// Runs `call` with the epoch advancing until it returns or its deadline
    /// passes.
    fn guarded<R>(
        &mut self,
        call: impl AsyncFnOnce(&mut Store<Data>) -> wasmtime::Result<R>,
    ) -> Result<R, Diagnostic> {
        let deadline = Instant::now().checked_add(self.limits.call_deadline);
        let program_runs = self.store.data().host.kiln.program_runs.clone();
        program_runs.arm(PROGRAM_DEADLINE);
        let passed = || {
            let deadline = program_runs.extend(deadline);
            deadline.is_some_and(|deadline| Instant::now() >= deadline)
        };
        let data = self.store.data_mut();
        data.deadline = deadline;
        data.host.kiln.deadline = deadline;
        data.call_deadline.set(deadline);
        data.timed_out = false;
        data.limiter.clear_refused();
        self.store.set_epoch_deadline(1);
        let ticking = ticking();
        let store = &mut self.store;
        let returned = wasmtime_wasi::runtime::in_tokio(async {
            let mut call = pin!(call(store));
            poll_fn(|cx| {
                if let Poll::Ready(returned) = call.as_mut().poll(cx) {
                    return Poll::Ready(Some(returned));
                }
                if passed() {
                    return Poll::Ready(None);
                }
                wake_on_tick(cx.waker());
                Poll::Pending
            })
            .await
        });
        drop(ticking);
        let overran = passed();
        program_runs.disarm();
        let data = self.store.data_mut();
        data.deadline = None;
        data.host.kiln.deadline = None;
        data.call_deadline.set(None);
        if std::mem::take(&mut data.painted) {
            data.paint.repaint();
        }
        let timed_out = data.timed_out || overran;
        match returned {
            Some(Ok(returned)) if !timed_out => Ok(returned),
            Some(Err(error)) if !timed_out => Err(self.diagnose(&error)),
            _ => {
                let deadline = self.limits.call_deadline;
                Err(self.diagnosis(
                    Reason::Timeout,
                    tr!(
                        "workbench-extensions-plugin-deadline",
                        deadline = format!("{:?}", deadline)
                    )
                    .into(),
                ))
            }
        }
    }

    fn diagnose(&self, error: &wasmtime::Error) -> Diagnostic {
        let reason = if self.store.data().limiter.refused() {
            Reason::Memory
        } else if error.is::<Trap>() {
            Reason::Trap
        } else {
            Reason::Protocol
        };
        self.diagnosis(reason, format!("{error:?}"))
    }

    fn diagnosis(&self, reason: Reason, message: String) -> Diagnostic {
        Diagnostic {
            plugin: self.id.clone(),
            reason,
            message,
        }
    }
}

// The epoch ticker for this host's calls: kiln-plugin's advances the
// shared engine's epoch only for its own runner's calls.

/// How often the epoch advances while a call runs.
const EPOCH: Duration = Duration::from_millis(2);

/// How many calls are running, which the ticker waits for.
static RUNNING: Mutex<usize> = Mutex::new(0);
static STARTED: Condvar = Condvar::new();

/// The calls to wake on the next tick.
static WAITING: Mutex<Vec<Waker>> = Mutex::new(Vec::new());

/// A call running: the epoch advances until it drops.
struct Ticking;

impl Drop for Ticking {
    fn drop(&mut self) {
        *lock(&RUNNING) -= 1;
    }
}

/// Starts the ticker for `engine` on first use: an error, then and from then
/// on, if it couldn't be started, as nothing would enforce a call's
/// deadline.
fn ticker(engine: &PluginEngine) -> Result<(), String> {
    static TICKER: OnceLock<Result<(), String>> = OnceLock::new();
    TICKER
        .get_or_init(|| {
            start_ticker(engine.engine().clone(), |tick| {
                thread::Builder::new()
                    .name("plugin-host-epoch".into())
                    .spawn(tick)
                    .map(drop)
            })
        })
        .clone()
}

/// Starts, through `spawn`, the thread that advances `engine`'s epoch and
/// wakes the waiting calls every [`EPOCH`] while a call runs.
fn start_ticker(
    engine: Engine,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> io::Result<()>,
) -> Result<(), String> {
    spawn(Box::new(move || {
        loop {
            drop(
                STARTED
                    .wait_while(lock(&RUNNING), |running| *running == 0)
                    .unwrap_or_else(PoisonError::into_inner),
            );
            thread::sleep(EPOCH);
            engine.increment_epoch();
            std::mem::take(&mut *lock(&WAITING))
                .into_iter()
                .for_each(Waker::wake);
        }
    }))
    .map_err(|error| {
        tr!(
            "workbench-extensions-plugin-no-ticker",
            error = error.to_string()
        )
        .into()
    })
}

/// Keeps the epoch advancing until the guard drops: the ticker started
/// before the plugin loaded.
fn ticking() -> Ticking {
    *lock(&RUNNING) += 1;
    STARTED.notify_all();
    Ticking
}

/// What a cancelled load of plugin `id` says.
fn cancelled(id: &str) -> Diagnostic {
    Diagnostic {
        plugin: id.to_owned(),
        reason: Reason::Protocol,
        message: tr!("workbench-extensions-plugin-load-cancelled").into(),
    }
}

/// Wakes `waker` on the next tick.
fn wake_on_tick(waker: &Waker) {
    let mut waiting = lock(&WAITING);
    if !waiting.iter().any(|waiting| waiting.will_wake(waker)) {
        waiting.push(waker.clone());
    }
}

#[path = "plugin_jobs.rs"]
pub(crate) mod plugin_jobs;

#[cfg(test)]
#[path = "plugin_host_paint_tests.rs"]
mod plugin_host_paint_tests;

#[cfg(test)]
#[path = "plugin_host_tests.rs"]
pub(crate) mod plugin_host_tests;

#[cfg(test)]
#[path = "plugin_bindings_tests.rs"]
mod plugin_bindings_tests;

#[cfg(test)]
#[path = "plugin_bindings_ui_tests.rs"]
mod plugin_bindings_ui_tests;

#[cfg(test)]
mod programs_tests {
    use super::*;

    #[test]
    fn allow_grants_nothing_when_programs_resolve_differently_than_shown() {
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "tool.cmd" } else { "tool" };
        let write = |body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        };
        write("#!/bin/sh\necho one\n");
        let requested: fe_command::Grants = [Capability::parse("process.spawn:tool").unwrap()]
            .into_iter()
            .collect();
        let path = Some(dir.path().as_os_str().to_owned());
        let pending = PendingPluginGrant {
            id: "acme.tool".into(),
            name: "Acme Tool".into(),
            version: (1, 0, 0),
            license: "MIT".into(),
            dir: dir.path().to_owned(),
            programs: programs(&requested, path.clone()).unwrap(),
            requested,
            background: None,
            ask: PluginAsk::Install,
        };
        let store = GrantStore::new(dir.path().join("grants.json"));

        // Replaced after the prompt showed it: nothing is granted.
        write("#!/bin/sh\necho two, which is longer\n");
        assert_eq!(
            grant_shown(&store, &pending, false, path.clone()),
            Ok(false)
        );
        assert!(
            store
                .get("acme.tool")
                .unwrap()
                .is_none_or(|record| record.granted.is_empty())
        );

        // As shown, it is granted.
        let pending = PendingPluginGrant {
            programs: programs(&pending.requested, path.clone()).unwrap(),
            ..pending
        };
        assert_eq!(grant_shown(&store, &pending, false, path), Ok(true));
        assert!(!store.get("acme.tool").unwrap().unwrap().granted.is_empty());
    }

    #[test]
    fn a_users_data_quota_is_held_to_the_ceiling_over_the_manifests() {
        let manifest = BackgroundLimits {
            data_bytes: Some(1 << 30),
            ..BackgroundLimits::default()
        };
        let ceilings = Ceilings::for_ram(16 << 30);
        let user = |data: &str| fe_config::settings::PluginLimitsSettings {
            background_data: Some(data.into()),
            ..Default::default()
        };
        // The manifest's, with no setting; the user's over it; a ceiling of 2 GiB.
        let (_, background) = effective_limits(Limits::default(), &manifest, None, &ceilings);
        assert_eq!(background.data_quota(), 1 << 30);
        let (_, background) = effective_limits(
            Limits::default(),
            &manifest,
            Some(&user("64MiB")),
            &ceilings,
        );
        assert_eq!(background.data_quota(), 64 << 20);
        let (_, background) =
            effective_limits(Limits::default(), &manifest, Some(&user("8GiB")), &ceilings);
        assert_eq!(background.data_quota(), 2 << 30);
    }

    #[test]
    fn a_lowered_user_limit_beats_the_manifest_and_a_raised_one_stops_at_the_ceiling() {
        let manifest = BackgroundLimits {
            memory_bytes: 1 << 30,
            wall: Duration::from_secs(30 * 60),
            data_bytes: None,
        };
        let ceilings = Ceilings::for_ram(16 << 30);
        let user = |memory: &str, wall: &str| fe_config::settings::PluginLimitsSettings {
            background_memory: Some(memory.into()),
            background_wall: Some(wall.into()),
            call_deadline_ms: Some(250),
            memory: Some("128MiB".into()),
            background_data: None,
        };

        // No setting: the manifest's, held to the ceilings.
        let (limits, background) = effective_limits(Limits::default(), &manifest, None, &ceilings);
        assert_eq!(limits, Limits::default());
        assert_eq!(background, manifest);

        // Lowered: the user's value wins.
        let lowered = user("512MiB", "5m");
        let (limits, background) =
            effective_limits(Limits::default(), &manifest, Some(&lowered), &ceilings);
        assert_eq!(background.memory_bytes, 512 << 20);
        assert_eq!(background.wall, Duration::from_secs(5 * 60));
        assert_eq!(limits.call_deadline, Duration::from_millis(250));
        assert_eq!(limits.memory_bytes, 128 << 20);

        // Raised past this computer's ceilings: lowered to them.
        let small = Ceilings::for_ram(2 << 30);
        let raised = user("2GiB", "60m");
        let (_, background) = effective_limits(Limits::default(), &manifest, Some(&raised), &small);
        assert_eq!(background.memory_bytes, 512 << 20);
        assert_eq!(background.wall, Duration::from_secs(60 * 60));
    }

    #[test]
    fn raised_background_limits_ask_again_and_lowered_ones_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let store = GrantStore::new(dir.path().join("grants.json"));
        let requested: fe_command::Grants = [Capability::parse("buffer.read").unwrap()]
            .into_iter()
            .collect();
        let limits = |memory_mib: u64, wall_min: u64| BackgroundLimits {
            memory_bytes: memory_mib << 20,
            wall: Duration::from_secs(wall_min * 60),
            data_bytes: None,
        };
        let decide = |background: &BackgroundLimits| {
            decide_with_background(
                &store,
                "acme.tool",
                (2, 0, 0),
                &requested,
                background,
                std::ffi::OsStr::new(""),
            )
            .unwrap()
        };
        store
            .grant("acme.tool", (1, 0, 0), &requested, &[], false)
            .unwrap();
        store
            .accept_background("acme.tool", limits(512, 30))
            .unwrap();

        // More memory, or more time: asks, with no capability added.
        for raised in [limits(1024, 30), limits(512, 60)] {
            assert!(
                matches!(decide(&raised), Decision::Escalation { ref added, .. } if added.is_empty())
            );
        }

        // Declined, the same request isn't asked again; a different one is.
        let raised = limits(1024, 30);
        store
            .decline_with_background("acme.tool", &requested, raised)
            .unwrap();
        assert!(matches!(decide(&raised), Decision::Declined));
        assert!(matches!(
            decide(&limits(2048, 30)),
            Decision::Escalation { .. }
        ));

        // Pending or declined, the old version's record is as it was.
        let kept = store.get("acme.tool").unwrap().unwrap();
        assert_eq!(kept.version, Some((1, 0, 0)));
        assert_eq!(kept.granted, requested);

        // The same, or lower, loads (and moves the record to the new version).
        assert!(matches!(decide(&limits(512, 30)), Decision::Load(_)));
        assert!(matches!(decide(&limits(256, 10)), Decision::Load(_)));
        store
            .accept_background("acme.tool", limits(512, 30))
            .unwrap();

        // Accepted, it loads, and the record moves to the new version.
        store.accept_background("acme.tool", raised).unwrap();
        assert!(matches!(decide(&raised), Decision::Load(_)));
        assert_eq!(
            store.get("acme.tool").unwrap().unwrap().version,
            Some((2, 0, 0))
        );

        // A declined install asks again when only its limits change.
        let fresh = GrantStore::new(dir.path().join("fresh.json"));
        fresh
            .decline_with_background("new.tool", &requested, limits(256, 10))
            .unwrap();
        let again = |background: &BackgroundLimits| {
            decide_with_background(
                &fresh,
                "new.tool",
                (1, 0, 0),
                &requested,
                background,
                std::ffi::OsStr::new(""),
            )
            .unwrap()
        };
        assert!(matches!(again(&limits(256, 10)), Decision::Declined));
        assert!(matches!(again(&limits(512, 10)), Decision::Prompt(_)));
    }

    #[test]
    fn an_unresolved_program_does_not_drop_the_others() {
        let requested: fe_command::Grants = [
            Capability::parse("process.spawn:no-such-program-t1689").unwrap(),
            Capability::parse(if cfg!(windows) {
                "process.spawn:cmd"
            } else {
                "process.spawn:sh"
            })
            .unwrap(),
        ]
        .into_iter()
        .collect();
        let found = resolved_programs(&requested, &kiln::core::platform::system_path());
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn programs_fall_back_to_system_path_when_path_unset() {
        let name = if cfg!(windows) { "cmd" } else { "sh" };
        let requested: fe_command::Grants =
            [Capability::parse(&format!("process.spawn:{name}")).unwrap()]
                .into_iter()
                .collect();
        let found = programs(&requested, None).unwrap();
        assert_eq!(found.len(), 1);
        let system = kiln::core::platform::system_path();
        let dir = found[0].path.parent().unwrap();
        assert!(std::env::split_paths(&system).any(|entry| entry == dir));
    }
}

#[path = "plugin_language.rs"]
mod plugin_language;
#[cfg(test)]
pub(crate) use plugin_language::{Notes, notes};
