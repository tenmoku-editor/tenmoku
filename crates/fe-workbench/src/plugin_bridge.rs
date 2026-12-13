//! What a loaded plugin reaches of the editor: the open buffers, through
//! fe-plugin's [`BufferAccess`], a place to open in a window, through its
//! [`Navigator`], and the editor's commands, through kiln-plugin's
//! [`Dispatcher`].
//!
//! - **Buffer ids.** Each open buffer has one `u64` id, the same in every
//!   split and window showing it, kept while any of them is open and never
//!   given to another buffer in the session ([`buffer_id`]). A plugin reads,
//!   edits and proposes by it; events and decorations name buffers by it
//!   too. Its version, as plugins see it, goes up by one with each change
//!   to its text seen since the last. Only a buffer of the workspace has
//!   one, shown in a trusted local window: of a file inside a trusted local
//!   window's root, where it leads, or untitled ([`open_editors`]), as a
//!   plugin's `fs` grant reaches only those roots (a remote window's root
//!   is a host's path, never one of them). Any other has no id, and none of its
//!   events are sent; one that leaves the workspace (its root untrusted,
//!   saved elsewhere) loses its id as a closed one does.
//! - **Buffers.** The buffers live on the main thread, where their views
//!   are, and a plugin calls on its own thread, so each call is handed off
//!   to the main thread with a bounded wait: the plugin waits for it until
//!   its call's deadline ([`CallDeadline`]), which counts only the
//!   plugin's own time, plus what is left of the call's program share
//!   ([`kiln_plugin::limits::PROGRAM_DEADLINE`]), and no longer, the import
//!   failing then. The time it waited is charged to that share, as a
//!   program run's or a `net.fetch`'s is, so a stalled main thread doesn't
//!   run the call past its deadline. A background job's waits count against
//!   its wall time instead. A call the main thread hasn't started by then
//!   never runs ([`Handoff`]). A read gives the text, version, path
//!   and language; an edit goes in through [`fe_buffer::Buffer::edit_from`]
//!   under `Origin::Host("<id>")`, one undo step, refused as a conflict
//!   once the buffer has moved past the version the plugin named; a
//!   proposal is shown in an editor of the buffer, the active window's if
//!   one, for the user to accept or reject.
//! - **Navigation.** A plugin's `open`, once fe-plugin has admitted it
//!   ([`fe_plugin::navigation`]), opens in a window of the trusted root it
//!   is inside, the active one if it is one, which comes to the front with
//!   the file's tab focused and its range selected, as a jump to a
//!   definition does: back returns from it.
//! - **Commands.** A plugin's invocation (actor `Host("<id>")`, source
//!   `Script`) of an editor command runs on the active editor of the
//!   active window as a [`RunCommand`]. The editor's registry authorizes it
//!   against the [`CommandHost`] as its `PluginPolicy`
//!   ([`fe_gpui::commands::set_plugin_policy`]); the refusal a plugin hears
//!   is the same registry's, checked first, naming what it lacks.
//!   `editor.save`, though granted, is refused for an untitled buffer, for
//!   a file outside the workspace roots (where it leads, symlinks
//!   followed, dangling ones included) and while a save of the buffer is
//!   under way; it runs without the save hook (format on save), so that
//!   the file it writes is the one checked. One of the workbench
//!   commands open to plugins ([`crate::plugin_access`]) is authorized by
//!   that module's registry and runs as its typed command in the active
//!   window. Any other workbench command, and any plugin's own command, is
//!   refused.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use fe_buffer::{BufferId, BufferSnapshot, Origin, Version};
use fe_command::{
    Actor, CommandError, DispatchError, Invocation, PluginDenied, PluginPolicy, Registry,
};
use fe_editor::commands::Editor;
use fe_gpui::{EditorView, commands::RunCommand};
use fe_plugin::{
    editor::{BufferAccess, BufferText, Proposal},
    fastedit::editor::language::Position,
    navigation::{Destination, Navigator},
};
use fe_text::Point;
use gpui::{
    AnyWindowHandle, App, Context, Entity, Focusable as _, Global, Subscription, Window,
    WindowHandle,
};
use kiln_l10n::{tr, verbatim};
use kiln_plugin::{
    bindings::Error,
    commands::{CommandHost, Dispatcher, Request},
    process::ProgramBudget,
};

use crate::{
    Workbench,
    pane::{Pane, Reveal},
    plugin_access::{self, Forward, WorkbenchCommands},
};

/// The editor command a plugin runs only on a file inside the workspace.
const SAVE: &str = "editor.save";

/// Work a plugin's thread hands the main thread.
type Job = Box<dyn FnOnce(&Served, &mut App) + Send>;

/// The plugins' way to the main thread. Clones share it.
#[derive(Clone)]
pub(crate) struct Bridge {
    jobs: async_channel::Sender<Job>,
}

/// The main thread's end of a [`Bridge`], until [`serve`] takes it.
pub(crate) struct Jobs(async_channel::Receiver<Job>);

impl Bridge {
    pub(crate) fn new() -> (Self, Jobs) {
        let (jobs, received) = async_channel::unbounded();
        (Self { jobs }, Jobs(received))
    }

    /// What the [`CommandHost`] hands plugins' invocations to.
    pub(crate) fn dispatcher(&self) -> Arc<dyn Dispatcher> {
        Arc::new(EditorCommands(self.clone()))
    }

    /// The open buffers, for a plugin whose calls end at `deadline`, or
    /// `fallback` from the wait when no call has set one.
    pub(crate) fn buffers(
        &self,
        deadline: CallDeadline,
        fallback: Duration,
    ) -> Box<dyn BufferAccess> {
        Box::new(Buffers {
            bridge: self.clone(),
            deadline,
            fallback,
            cancelled: None,
        })
    }

    /// As [`Self::buffers`], for a plugin's background job, which stops waiting at once when
    /// `cancelled` turns true: what it handed the main thread and wasn't started then never runs.
    pub(crate) fn buffers_unless(
        &self,
        deadline: CallDeadline,
        fallback: Duration,
        cancelled: Cancelled,
    ) -> Box<dyn BufferAccess> {
        Box::new(Buffers {
            bridge: self.clone(),
            deadline,
            fallback,
            cancelled: Some(cancelled),
        })
    }

    /// The editors a plugin's `open` reaches, waited for as
    /// [`Self::buffers`] waits.
    pub(crate) fn navigator(
        &self,
        deadline: CallDeadline,
        fallback: Duration,
    ) -> Box<dyn Navigator> {
        Box::new(Editors(Buffers {
            bridge: self.clone(),
            deadline,
            fallback,
            cancelled: None,
        }))
    }

    /// Open buffer `buffer` as plugins know it, if it is still at
    /// `version`: its id and plugin version, and its text. Read on the main
    /// thread, waited for until `deadline` or until `cancelled` ([`Handoff`]).
    pub(crate) fn plugin_buffer(
        &self,
        buffer: BufferId,
        version: Version,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<(u64, u64, fe_buffer::Text)> {
        let found = self.on_main_unless(deadline, Some(cancelled), move |_, cx| {
            let (id, plugin_version, editor) = (open_editors(cx).into_iter())
                .find(|(.., editor)| editor.read(cx).model().buffer().id() == buffer)?;
            let model = editor.read(cx).model();
            let now = model.buffer();
            (now.version() == version).then(|| (id, plugin_version, now.text().clone()))
        });
        found.ok().flatten()
    }

    /// The roots open in a window now, the active window's, and the files
    /// open in an editor at their versions now, as plugins' language
    /// providers are asked about them. Read on the main thread, waited for
    /// until `deadline` or until `cancelled` ([`Handoff`]).
    pub(crate) fn plugin_open(
        &self,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Opened> {
        let found = self.on_main_unless(deadline, Some(cancelled), move |_, cx| {
            let roots = (crate::plugin_host::open_roots(cx).into_iter())
                .map(|(root, _)| root)
                .collect();
            let active = (cx.active_window())
                .and_then(|window| window.downcast::<Workbench>())
                .and_then(|window| window.read(cx).ok())
                .and_then(|workbench| workbench.root().map(Path::to_owned));
            let files = (open_editors(cx).into_iter())
                .filter_map(|(.., editor)| {
                    let model = editor.read(cx).model();
                    let buffer = model.buffer();
                    let open = fe_lsp::external::ExternalOpen {
                        buffer: buffer.id(),
                        version: buffer.version(),
                        text: buffer.text().clone(),
                    };
                    Some((model.path()?.to_owned(), open))
                })
                .collect();
            Opened {
                roots,
                active,
                files,
            }
        });
        found.ok()
    }

    /// Runs `job` on the main thread and waits for what it returns, until
    /// `deadline` ([`Handoff`]).
    #[cfg(test)]
    fn on_main<R: Send + 'static>(
        &self,
        deadline: Instant,
        job: impl FnOnce(&Served, &mut App) -> R + Send + 'static,
    ) -> Result<R, Error> {
        self.on_main_unless(deadline, None, job)
    }

    /// Runs `job` on the main thread and waits for what it returns, until
    /// `deadline` ([`Handoff`]). A plugin whose `cancelled` turns true stops
    /// waiting at once: a job the main thread hasn't started then never runs.
    fn on_main_unless<R: Send + 'static>(
        &self,
        deadline: Instant,
        cancelled: Option<&dyn Fn() -> bool>,
        job: impl FnOnce(&Served, &mut App) -> R + Send + 'static,
    ) -> Result<R, Error> {
        let handoff = Handoff::new(deadline);
        self.hand(&handoff, job)?;
        handoff.wait_unless(cancelled)
    }

    /// As [`Self::on_main_unless`], for a background job's `cancelled`: the main thread looks at
    /// it too, as it comes to the job, so a job handed over before the job was stopped never
    /// starts after, whether or not the plugin has looked since.
    fn on_main_cancelled_by<R: Send + 'static>(
        &self,
        deadline: Instant,
        cancelled: Cancelled,
        job: impl FnOnce(&Served, &mut App) -> R + Send + 'static,
    ) -> Result<R, Error> {
        let handoff = Handoff::cancelled_by(deadline, Some(Arc::clone(&cancelled)));
        self.hand(&handoff, job)?;
        handoff.wait_unless(Some(&*cancelled))
    }

    /// Hands `job` to the main thread, to run if `handoff` [starts](Handoff::start).
    fn hand<R: Send + 'static>(
        &self,
        handoff: &Arc<Handoff<R>>,
        job: impl FnOnce(&Served, &mut App) -> R + Send + 'static,
    ) -> Result<(), Error> {
        let theirs = Arc::clone(handoff);
        let sent = self.jobs.try_send(Box::new(move |served, cx| {
            if theirs.start() {
                theirs.finish(job(served, cx));
            }
        }));
        sent.map_err(|_| Error::Failed(tr!("workbench-extensions-bridge-closed").into()))
    }
}

/// How often a wait that may be cancelled looks for it.
const CANCEL_CHECK: Duration = Duration::from_millis(25);

/// A job handed to the main thread, and what came of it. The plugin waits
/// for it until the deadline and no longer, whether or not it has started:
/// in an interactive call, the call's own deadline plus what is left of its
/// program share, which the wait is then charged to, so the call's deadline
/// moves back by it; in a background job, its deadline, the wait counting
/// against the job's wall time.
/// The main thread doesn't start it once the deadline has passed or the
/// plugin has stopped waiting; one it started before then runs to its end,
/// as nothing on the main thread stops halfway, and what it returns is
/// dropped if the plugin has stopped waiting. A background job's isn't started
/// once the job is being stopped either.
struct Handoff<R> {
    deadline: Instant,
    /// A background job's: whether it is being stopped.
    cancelled: Option<Cancelled>,
    slot: Mutex<Slot<R>>,
    done: Condvar,
}

enum Slot<R> {
    Waiting,
    Running,
    Done(R),
    /// The plugin stopped waiting, or the deadline passed before it started.
    Abandoned,
}

impl<R> Handoff<R> {
    fn new(deadline: Instant) -> Arc<Self> {
        Self::cancelled_by(deadline, None)
    }

    /// One the main thread doesn't start once `cancelled` turns true.
    fn cancelled_by(deadline: Instant, cancelled: Option<Cancelled>) -> Arc<Self> {
        Arc::new(Self {
            deadline,
            cancelled,
            slot: Mutex::new(Slot::Waiting),
            done: Condvar::new(),
        })
    }

    /// The main thread's side: whether to run the job, then to [`finish`]
    /// it. Not once the plugin has stopped waiting, the deadline passed, or
    /// the background job it is for is being stopped.
    ///
    /// [`finish`]: Handoff::finish
    fn start(&self) -> bool {
        let mut slot = lock(&self.slot);
        let stopped = self.cancelled.as_ref().is_some_and(|stopped| stopped());
        if !matches!(*slot, Slot::Waiting) || Instant::now() >= self.deadline || stopped {
            *slot = Slot::Abandoned;
            return false;
        }
        *slot = Slot::Running;
        true
    }

    /// Hands the plugin what the job returned, if it still waits.
    fn finish(&self, returned: R) {
        let mut slot = lock(&self.slot);
        if matches!(*slot, Slot::Running) {
            *slot = Slot::Done(returned);
            self.done.notify_all();
        }
    }

    /// The plugin's side: what the job returned, if it returns by the
    /// deadline.
    #[cfg(test)]
    fn wait(&self) -> Result<R, Error> {
        self.wait_unless(None)
    }

    /// As [`Self::wait`], but stops waiting, abandoning the job, once `cancelled` is set.
    fn wait_unless(&self, cancelled: Option<&dyn Fn() -> bool>) -> Result<R, Error> {
        let mut slot = lock(&self.slot);
        loop {
            match std::mem::replace(&mut *slot, Slot::Abandoned) {
                Slot::Done(returned) => return Ok(returned),
                _ if cancelled.is_some_and(|stop| stop()) => {
                    return Err(Error::Denied(verbatim!("the plugin was unloaded").into()));
                }
                waiting => {
                    let left = self.deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        let started = matches!(waiting, Slot::Running);
                        let message = match started {
                            true => tr!("workbench-extensions-bridge-unfinished"),
                            false => tr!("workbench-extensions-bridge-unanswered"),
                        };
                        return Err(Error::Failed(message.into()));
                    }
                    *slot = waiting;
                    // A plugin that may be cancelled looks for it between waits.
                    let left = match cancelled {
                        Some(_) => left.min(CANCEL_CHECK),
                        None => left,
                    };
                    slot = (self.done)
                        .wait_timeout(slot, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
        }
    }
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// When a plugin's running call must end, which its runner sets and clears
/// around each call, moved back by what the call's program share was
/// charged (its program runs, fetches and waits on the app), as the
/// runner's is. Clones share it.
#[derive(Clone, Default)]
pub(crate) struct CallDeadline {
    deadline: Arc<Mutex<Option<Instant>>>,
    program_runs: ProgramBudget,
}

impl CallDeadline {
    /// One that what is charged to `program_runs` moves back.
    pub(crate) fn new(program_runs: ProgramBudget) -> Self {
        Self {
            deadline: Arc::default(),
            program_runs,
        }
    }

    pub(crate) fn set(&self, deadline: Option<Instant>) {
        *lock(&self.deadline) = deadline;
    }

    fn get(&self) -> Option<Instant> {
        self.program_runs.extend(*lock(&self.deadline))
    }
}

/// Takes the plugins' jobs from `jobs` on the main thread, checking their
/// invocations against `policy`, which the editor's registry checks them
/// against too from now on.
pub(crate) fn serve(jobs: Jobs, policy: &CommandHost, cx: &mut App) {
    let served = Served::new(Arc::new(policy.clone()), cx);
    cx.spawn(async move |cx| {
        while let Ok(job) = jobs.0.recv().await {
            cx.update(|cx| job(&served, cx));
        }
    })
    .detach();
}

/// What the main thread runs plugins' jobs with.
pub(crate) struct Served {
    /// What plugins may do: their grants and the workspace.
    policy: Arc<dyn PluginPolicy>,
    /// The editor's commands, to check a plugin's invocation against before
    /// it runs.
    registry: Registry<Editor>,
    /// The workbench's commands open to plugins, which check a plugin's
    /// invocation and run it.
    workbench: Registry<WorkbenchCommands>,
    /// Whether an invocation of a plugin's ran since it was last cleared.
    ran: Rc<Cell<bool>>,
}

impl Served {
    /// Checks plugins' invocations against `policy`, which the editor's
    /// registry checks them against too from now on.
    pub(crate) fn new(policy: Arc<dyn PluginPolicy>, cx: &mut App) -> Self {
        fe_gpui::commands::set_plugin_policy(Arc::clone(&policy));
        let mut registry = fe_editor::commands::registry();
        registry.set_plugin_policy(Arc::clone(&policy));
        let mut workbench = plugin_access::registry();
        workbench.set_plugin_policy(Arc::clone(&policy));
        let ran = Rc::new(Cell::new(false));
        let heard = Rc::clone(&ran);
        fe_gpui::commands::observe_invocations(cx, move |invocation| {
            if matches!(invocation.actor, Actor::Host(_)) {
                heard.set(true);
            }
        });
        Self {
            policy,
            registry,
            workbench,
            ran,
        }
    }

    /// Runs `invocation`: a workbench command open to plugins in the active
    /// window, an editor command on the active editor of the active window,
    /// if the registry it's in lets the plugin run it there.
    pub(crate) fn run(&self, invocation: &Invocation, cx: &mut App) -> Result<(), DispatchError> {
        let command = &invocation.command;
        let failed = |message: &str| DispatchError::Failed {
            command: command.clone(),
            error: CommandError(message.to_owned()),
        };
        if self.workbench.get(command).is_some() {
            let window = (cx.active_window())
                .and_then(|window| window.downcast::<Workbench>())
                .ok_or_else(|| failed(&tr!("workbench-extensions-bridge-no-window")))?;
            return AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| {
                    let mut forward = Forward {
                        invocation: invocation.clone(),
                        window,
                        cx,
                    };
                    self.workbench.dispatch(&mut forward, invocation).map(drop)
                })
                .map_err(|_| failed(&tr!("workbench-extensions-bridge-window-closed")))?;
        }
        if self.registry.get(command).is_none()
            && let Actor::Host(plugin) = &invocation.actor
        {
            // Another workbench command, or a plugin's.
            let typed = kiln::platform::command_actions::typed_command(command, cx).is_some();
            if typed || plugin_access::is_plugin_command(&*self.policy, command) {
                return Err(plugin_access::undeclared(plugin, command).into());
            }
        }
        let invocation = invocation.clone().context(fe_editor::commands::context());
        self.registry.validate(&invocation)?;
        let window = (cx.active_window())
            .and_then(|window| window.downcast::<Workbench>())
            .ok_or_else(|| failed(&tr!("workbench-extensions-bridge-no-window")))?;
        let editor = (window.read(cx).ok())
            .and_then(|workbench| workbench.active_editor(cx).cloned())
            .ok_or_else(|| failed(&tr!("workbench-extensions-bridge-no-editor")))?;
        self.may_reach(&invocation, window, &editor, cx)?;
        // A plugin's save is checked against the file it writes: none queued
        // before it, which would write wherever the buffer's path is by
        // then, and no save hook, so that the save takes its path now.
        let saves = command.as_str() == SAVE;
        let mut hook = None;
        if saves {
            let view = editor.read(cx);
            if view.is_saving() {
                return Err(failed(&tr!("workbench-extensions-bridge-saving")));
            }
            let path = view.model().path().map(Path::to_owned);
            self.may_save(&invocation, path.as_deref())?;
            hook = editor.update(cx, |view, _| {
                let hook = view.save_hook().cloned();
                view.set_save_hook(None);
                hook
            });
        }
        self.ran.set(false);
        let run = RunCommand(invocation.clone());
        let dispatched = window.update(cx, |_, window, cx| {
            editor.focus_handle(cx).dispatch_action(&run, window, cx);
        });
        if hook.is_some() {
            // Put back, unless the host set another meanwhile.
            editor.update(cx, |view, _| {
                if view.save_hook().is_none() {
                    view.set_save_hook(hook);
                }
            });
        }
        dispatched.map_err(|_| failed(&tr!("workbench-extensions-bridge-window-closed")))?;
        match self.ran.take() {
            true => Ok(()),
            false => Err(failed(&tr!("workbench-extensions-bridge-not-run"))),
        }
    }

    /// Refuses a plugin's editor command on `editor`, of the active window
    /// `window`, unless plugins reach its buffer ([`reachable`]): a command
    /// runs only where a plugin could read or edit the buffer by its id.
    fn may_reach(
        &self,
        invocation: &Invocation,
        window: WindowHandle<Workbench>,
        editor: &Entity<EditorView>,
        cx: &App,
    ) -> Result<(), PluginDenied> {
        let Actor::Host(plugin) = &invocation.actor else {
            return Ok(());
        };
        let roots = trusted_roots(cx);
        let view = editor.read(cx);
        let reached =
            (window.read(cx).ok()).is_some_and(|workbench| reachable(workbench, view, &roots, cx));
        if reached {
            return Ok(());
        }
        let Some(path) = view.model().path() else {
            return Err(PluginDenied::MissingPath {
                plugin: plugin.clone(),
                command: invocation.command.clone(),
                arg: "the buffer's file",
            });
        };
        Err(PluginDenied::OutsideWorkspace {
            plugin: plugin.clone(),
            command: invocation.command.clone(),
            arg: "the buffer's file",
            path: path.display().to_string(),
        })
    }

    /// Refuses a plugin's [`SAVE`] of the buffer at `path` unless it's a
    /// file inside a workspace root: not an untitled buffer, which saving
    /// would ask the user where to put, nor a file the plugin's
    /// `fs.write:workspace` doesn't reach.
    fn may_save(&self, invocation: &Invocation, path: Option<&Path>) -> Result<(), PluginDenied> {
        let Actor::Host(plugin) = &invocation.actor else {
            return Ok(());
        };
        let Some(path) = path else {
            return Err(PluginDenied::MissingPath {
                plugin: plugin.clone(),
                command: invocation.command.clone(),
                arg: "the buffer's file",
            });
        };
        let roots: Vec<PathBuf> = (self.policy.workspace_roots().iter())
            .filter_map(|root| resolved(root))
            .collect();
        if inside(path, &roots) {
            return Ok(());
        }
        Err(PluginDenied::OutsideWorkspace {
            plugin: plugin.clone(),
            command: invocation.command.clone(),
            arg: "the buffer's file",
            path: path.display().to_string(),
        })
    }
}

/// The most symlinks [`resolved`] follows in one path, as Linux's
/// `MAXSYMLINKS`: more is a loop, or as good as one.
const MAX_SYMLINKS: u32 = 40;

/// Where `path` leads, as a write to it would: symlinks followed one
/// component at a time as the OS follows them, so `..` after a symlink
/// leaves where it leads, and a symlink whose target doesn't exist yet,
/// which a save would create, counts as its target. A component that
/// doesn't exist is taken as named. `None` for a relative path, a symlink
/// loop and anything that can't be read, so that a file that can't be
/// checked isn't saved. As kiln's check of plugins' path args resolves
/// them.
fn resolved(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    if !path.is_absolute() {
        return None;
    }
    let owned = |component: Component<'_>| PathBuf::from(component.as_os_str());
    let mut rest: VecDeque<PathBuf> = path.components().map(owned).collect();
    let mut resolved = PathBuf::new();
    let mut symlinks = 0;
    while let Some(component) = rest.pop_front() {
        match component.components().next() {
            None | Some(Component::CurDir) => {}
            Some(Component::ParentDir) => {
                resolved.pop();
            }
            // An absolute symlink target starts over from its root.
            Some(Component::RootDir | Component::Prefix(_)) => resolved.push(&component),
            Some(Component::Normal(_)) => {
                let next = resolved.join(&component);
                match std::fs::symlink_metadata(&next) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        symlinks += 1;
                        if symlinks > MAX_SYMLINKS {
                            return None;
                        }
                        // Its target's components come next, from the
                        // symlink's folder.
                        let target = std::fs::read_link(&next).ok()?;
                        for component in target.components().rev() {
                            rest.push_front(owned(component));
                        }
                    }
                    Ok(_) => resolved = next,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        resolved = next;
                    }
                    Err(_) => return None,
                }
            }
        }
    }
    Some(resolved)
}

/// Whether `path` leads inside one of `roots`, each resolved already
/// ([`resolved`]): never a path that can't be resolved.
fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    resolved(path).is_some_and(|path| roots.iter().any(|root| path.starts_with(root)))
}

/// The roots plugins reach, resolved ([`resolved`]): the trusted local
/// windows' ([`crate::plugin_host::open_roots`]), the workspace a plugin's
/// `fs` grant reaches, whose files' buffers it reaches. A remote window's
/// root is a host's path, never one of them.
fn trusted_roots(cx: &App) -> Vec<PathBuf> {
    (crate::plugin_host::open_roots(cx).into_iter())
        .filter(|(_, trusted)| *trusted)
        .filter_map(|(root, _)| resolved(&root))
        .collect()
}

/// Whether plugins reach `editor`'s buffer through it, an editor of
/// `workbench`'s, the roots they reach being `roots`: the window is a
/// trusted local one (a remote window's files are a host's, which a path
/// here doesn't name), and its file leads inside one of them, or it is
/// untitled.
fn reachable(workbench: &Workbench, editor: &EditorView, roots: &[PathBuf], cx: &App) -> bool {
    workbench.root_trusted()
        && !workbench.is_remote(cx)
        && (editor.model().path()).is_none_or(|path| inside(path, roots))
}

/// Whether plugins reach buffer `buffer` now: an editor of it is one
/// [`open_editors`] lists, its file checked where it leads now.
fn reachable_buffer(buffer: BufferId, cx: &App) -> bool {
    let roots = trusted_roots(cx);
    (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter_map(|window| window.read(cx).ok())
        .any(|workbench| {
            (workbench.file_editors(cx).iter()).any(|editor| {
                let view = editor.read(cx);
                view.model().buffer().id() == buffer && reachable(workbench, view, &roots, cx)
            })
        })
}

/// Runs plugins' invocations on the main thread.
struct EditorCommands(Bridge);

impl Dispatcher for EditorCommands {
    fn dispatch(&self, request: Request) {
        // Dropped unsent, it's answered as not run.
        let job: Job = Box::new(move |served, cx| {
            request.run(|invocation| served.run(invocation, cx));
        });
        drop(self.0.jobs.try_send(job));
    }
}

/// Whether a plugin's background job is being stopped, which a wait on the main thread for it
/// looks at.
pub(crate) type Cancelled = Arc<dyn Fn() -> bool + Send + Sync>;

/// One plugin's way to the open buffers.
struct Buffers {
    bridge: Bridge,
    deadline: CallDeadline,
    fallback: Duration,
    /// A background job's: the wait stops once it is being stopped.
    cancelled: Option<Cancelled>,
}

impl Buffers {
    fn on_main<R: Send + 'static>(
        &self,
        job: impl FnOnce(&mut App) -> R + Send + 'static,
    ) -> Result<R, Error> {
        let deadline = self.deadline.get();
        let fallback = || Instant::now() + self.fallback;
        if let Some(cancelled) = &self.cancelled {
            // A background job's waits count against its wall time.
            let deadline = deadline.unwrap_or_else(fallback);
            return (self.bridge).on_main_cancelled_by(
                deadline,
                cancelled.clone(),
                move |_, cx| job(cx),
            );
        }
        let program_runs = &self.deadline.program_runs;
        let (Some(deadline), Some(share)) = (deadline, program_runs.remaining()) else {
            let deadline = deadline.unwrap_or_else(fallback);
            return (self.bridge).on_main_unless(deadline, None, move |_, cx| job(cx));
        };
        // An interactive call's wait on the main thread isn't the plugin's own time: it waits
        // into the call's program share, and what it waited is charged there, which moves the
        // call's deadline back, as a program run's or a fetch's does: the runner's, and the
        // store's for its own imports, which take it from `charge_elsewhere`.
        let started = Instant::now();
        let waited = deadline.checked_add(share).unwrap_or(deadline);
        let returned = (self.bridge).on_main_unless(waited, None, move |_, cx| job(cx));
        program_runs.charge_elsewhere(started.elapsed());
        returned
    }
}

/// One plugin's way to the windows' editors, waiting for the main thread as
/// its buffers do.
struct Editors(Buffers);

impl Navigator for Editors {
    fn trusted_roots(&mut self) -> Result<Vec<PathBuf>, Error> {
        self.0.on_main(|cx| {
            (crate::plugin_host::open_roots(cx).into_iter())
                .filter_map(|(root, trusted)| trusted.then_some(root))
                .collect()
        })
    }

    fn open(&mut self, destination: Destination) -> Result<(), Error> {
        self.0.on_main(move |cx| open(destination, cx))?
    }
}

/// Opens `destination` in a window of its root, trusted still: the active
/// one if it is one.
fn open(destination: Destination, cx: &mut App) -> Result<(), Error> {
    let active = cx.active_window().map(|window| window.window_id());
    let mut windows: Vec<WindowHandle<Workbench>> = (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter(|window| {
            window.read(cx).is_ok_and(|workbench| {
                workbench.root_trusted() && workbench.root() == Some(destination.root.as_path())
            })
        })
        .collect();
    windows.sort_by_key(|window| Some(window.window_id()) != active);
    // Its windows closed, or trusted no more, since it was admitted.
    let gone = || Error::Denied(tr!("workbench-extensions-bridge-window-closed").into());
    let window = windows.first().ok_or_else(gone)?;
    (window.update(cx, |workbench, window, cx| {
        window.activate_window();
        jump(workbench, &destination, window, cx);
    }))
    .map_err(|_| gone())
}

/// Opens `destination`'s file in `workbench`'s active pane, focused, with its
/// range selected, recording where the caret was for back to return to.
fn jump(
    workbench: &mut Workbench,
    destination: &Destination,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    let Destination {
        path, start, end, ..
    } = destination.clone();
    // A go-to-definition still running would jump away again.
    workbench.nav_state.goto.next();
    workbench.push_history(cx);
    // A range over rows is selected from the file's text, once there is one:
    // until then, the caret at its start.
    let last = if start.line == end.line { end } else { start };
    let reveal = Reveal {
        row: start.line,
        columns: start.byte as usize..last.byte as usize,
        within_row: true,
    };
    let pane = workbench.pane().clone();
    let serial = pane.update(cx, |pane, cx| {
        pane.open_at(path.clone(), Some(reveal), window, cx);
        pane.open_serial()
    });
    if start.line == end.line || extend(&pane, serial, &path, start, end, cx) {
        return;
    }
    let waiting: Rc<RefCell<Option<Subscription>>> = Rc::default();
    let held = waiting.clone();
    let subscription = cx.observe(&pane, move |_, pane, cx| {
        if extend(&pane, serial, &path, start, end, cx) {
            held.borrow_mut().take();
        }
    });
    *waiting.borrow_mut() = Some(subscription);
}

/// Selects all of `start..end`, a range over rows, once open `serial` of
/// `pane`, of `path`, has revealed its start: in the editor it revealed it
/// in, whichever pane is active by then. Not if another open in the pane has
/// superseded it, or the caret has moved since. True once there is nothing
/// left to wait for.
fn extend(
    pane: &Entity<Pane>,
    serial: u64,
    path: &Path,
    start: Position,
    end: Position,
    cx: &mut App,
) -> bool {
    let pane = pane.read(cx);
    if pane.open_serial() != serial {
        return true;
    }
    if pane.is_opening(path) {
        return false;
    }
    // None if the read failed, or the file is shown in a viewer.
    let Some(revealed) = pane.revealed().filter(|revealed| revealed.serial == serial) else {
        return true;
    };
    let editor = (pane.tabs().iter())
        .filter_map(|tab| tab.editor())
        .find(|editor| editor.entity_id() == revealed.editor)
        .cloned();
    let Some(editor) = editor else {
        return true;
    };
    if editor.read(cx).model().primary_selection() != revealed.selection {
        return true;
    }
    editor.update(cx, |editor, cx| {
        let text = editor.model().text();
        let offset = |at: Position| text.point_to_offset(Point::new(at.line, at.byte));
        let range = offset(start)..offset(end);
        editor.select_and_reveal(range, cx);
    });
    true
}

impl BufferAccess for Buffers {
    fn snapshot(&mut self, buffer: u64) -> Option<BufferText> {
        // A read the editor doesn't answer in time finds nothing; the call
        // has run out of time then anyway.
        self.on_main(move |cx| snapshot(buffer, cx)).ok().flatten()
    }

    fn edit(
        &mut self,
        buffer: u64,
        version: u64,
        edits: Vec<(Range<usize>, String)>,
        origin: Origin,
    ) -> Result<u64, Error> {
        self.on_main(move |cx| edit(buffer, version, edits, origin, cx))?
    }

    fn propose(&mut self, buffer: u64, proposal: Proposal) -> Result<(), Error> {
        self.on_main(move |cx| propose(buffer, proposal, cx))?
    }
}

/// The open buffers' ids and versions, by buffer.
#[derive(Default)]
struct BufferIds {
    /// The last id given.
    last: u64,
    open: HashMap<BufferId, Tracked>,
}

impl Global for BufferIds {}

/// An open buffer, as plugins know it.
struct Tracked {
    id: u64,
    /// The buffer's version when its plugin version last went up.
    seen: Version,
    version: u64,
    /// The buffer's version when plugins first heard of it: no older
    /// version has a plugin version.
    first: Version,
}

impl Tracked {
    /// Takes the buffer at `version`, newer than any seen, as its next
    /// plugin version.
    fn bump(&mut self, version: Version) {
        self.seen = version;
        self.version += 1;
    }
}

/// The open editors plugins reach, of every trusted local window: the tabs' and
/// the diff views' working sides ([`Workbench::file_editors`]), the active
/// window's first, each with its buffer's id and its plugin version. Only
/// those of a file inside a trusted local window's root, where it leads
/// ([`resolved`]: symlinks and `..` followed), and the untitled ones: the
/// workspace plugins' `fs` grants reach ([`reachable`]). A buffer no
/// editor plugins reach shows any more loses its id, as a closed one does:
/// shown again, it gets a new one. Plugins' events of the changes not sent
/// yet go first, so that each version they name is one counted here.
pub(crate) fn open_editors(cx: &mut App) -> Vec<(u64, u64, Entity<EditorView>)> {
    crate::plugin_events::catch_up(cx);
    let active = cx.active_window().map(|window| window.window_id());
    let mut windows: Vec<_> = (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .collect();
    windows.sort_by_key(|window| Some(window.window_id()) != active);
    let roots = trusted_roots(cx);
    let editors: Vec<_> = (windows.iter())
        .filter_map(|window| window.read(cx).ok())
        .flat_map(|workbench| {
            (workbench.file_editors(cx).into_iter())
                .filter(|editor| reachable(workbench, editor.read(cx), &roots, cx))
        })
        .map(|editor| {
            let buffer = editor.read(cx).model().buffer();
            (buffer.id(), buffer.version(), editor)
        })
        .collect();
    let open: HashSet<BufferId> = editors.iter().map(|(buffer, ..)| *buffer).collect();
    let ids = cx.default_global::<BufferIds>();
    let before = ids.open.len();
    ids.open.retain(|buffer, _| open.contains(buffer));
    let dropped = ids.open.len() < before;
    let mut given = false;
    let listed = (editors.into_iter())
        .map(|(buffer, version, editor)| {
            let tracked = ids.open.entry(buffer).or_insert_with(|| {
                ids.last += 1;
                given = true;
                Tracked {
                    id: ids.last,
                    seen: version,
                    version: 1,
                    first: version,
                }
            });
            if tracked.seen != version {
                tracked.bump(version);
            }
            (tracked.id, tracked.version, editor)
        })
        .collect();
    // Plugins hear of each id gone, and what's painted for them follows,
    // before a buffer back in their reach is known by its new one. A new id
    // is followed and painted too: once it has one, [`reach_moved`] finds
    // nothing to tell, and a bridge call may be what gave it, a link to its
    // file retargeted into a root with nothing else saying so.
    if dropped || given {
        crate::plugin_events::reach_changed(cx);
    }
    listed
}

/// Whether the buffers plugins reach now differ from those with an id:
/// one has left their reach or come into it since [`open_editors`] last
/// listed them, a link on the way to its file retargeted, say.
pub(crate) fn reach_moved(cx: &App) -> bool {
    let roots = trusted_roots(cx);
    let reached: HashSet<BufferId> = (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter_map(|window| window.read(cx).ok())
        .flat_map(|workbench| {
            (workbench.file_editors(cx).into_iter())
                .filter(|editor| reachable(workbench, editor.read(cx), &roots, cx))
                .map(|editor| editor.read(cx).model().buffer().id())
                .collect::<Vec<_>>()
        })
        .collect();
    let given: HashSet<BufferId> = (cx.try_global::<BufferIds>())
        .map(|ids| ids.open.keys().copied().collect())
        .unwrap_or_default();
    reached != given
}

/// The id plugins know buffer `buffer` by now, if it has one.
pub(crate) fn id(buffer: BufferId, cx: &App) -> Option<u64> {
    let ids = cx.try_global::<BufferIds>()?;
    ids.open.get(&buffer).map(|tracked| tracked.id)
}

/// Buffer `buffer`'s id and its plugin version at `version`, if it has an
/// id: an event tells of each change as it comes, so a version newer than
/// any seen is the next plugin version. An older one is the plugin version
/// it was given, such as a save's that finished after more typing: each
/// batch of edits since is one plugin version, counted in `snapshot`, of the
/// buffer at `version` or later. None if it was never given one,
/// or the buffer no longer keeps its edits back that far. None too once
/// plugins no longer reach it ([`reachable_buffer`]: its window untrusted,
/// its file saved elsewhere or a symlink on its way retargeted), so that
/// none of its events are sent: its id goes at the next
/// [`open_editors`], which is due then.
pub(crate) fn advance(
    buffer: BufferId,
    version: Version,
    snapshot: Option<&BufferSnapshot>,
    cx: &mut App,
) -> Option<(u64, u64)> {
    if !cx.default_global::<BufferIds>().open.contains_key(&buffer) {
        return None;
    }
    if !reachable_buffer(buffer, cx) {
        crate::plugin_events::reach_changed(cx);
        return None;
    }
    let tracked = cx.default_global::<BufferIds>().open.get_mut(&buffer)?;
    if version > tracked.seen {
        tracked.bump(version);
        return Some((tracked.id, tracked.version));
    }
    if version == tracked.seen {
        return Some((tracked.id, tracked.version));
    }
    let snapshot = snapshot?;
    if version < tracked.first || version < snapshot.oldest_version() {
        return None;
    }
    let behind = snapshot.edits_since(version).count() - snapshot.edits_since(tracked.seen).count();
    let given = tracked
        .version
        .checked_sub(behind as u64)
        .filter(|given| *given >= 1)?;
    Some((tracked.id, given))
}

/// The id plugins know `editor`'s buffer by, if it's open in a workbench.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the tests find an editor's buffer by it")
)]
pub(crate) fn buffer_id(editor: &Entity<EditorView>, cx: &mut App) -> Option<u64> {
    (open_editors(cx).into_iter())
        .find(|(_, _, open)| open == editor)
        .map(|(id, ..)| id)
}

/// An editor of buffer `buffer`, the active window's if one, and the
/// buffer's plugin version.
fn editor_of(buffer: u64, cx: &mut App) -> Result<(Entity<EditorView>, u64), Error> {
    (open_editors(cx).into_iter())
        .find(|(id, ..)| *id == buffer)
        .map(|(_, version, editor)| (editor, version))
        .ok_or_else(|| {
            let message = tr!(
                "workbench-extensions-bridge-no-buffer",
                buffer = buffer.to_string()
            );
            Error::NotFound(message.into())
        })
}

/// Buffer `buffer` as it is now, if it's open.
pub(crate) fn snapshot(buffer: u64, cx: &mut App) -> Option<BufferText> {
    let (editor, version) = editor_of(buffer, cx).ok()?;
    let view = editor.read(cx);
    let model = view.model();
    Some(BufferText {
        snapshot: model.buffer().snapshot(),
        version,
        path: model.path().map(|path| path.display().to_string()),
        language: (view.syntax()).map(|syntax| syntax.language().name().to_owned()),
    })
}

/// Applies `edits` to buffer `buffer` as one transaction under `origin`,
/// if it's still at plugin version `version`, and returns the version
/// after.
fn edit(
    buffer: u64,
    version: u64,
    edits: Vec<(Range<usize>, String)>,
    origin: Origin,
    cx: &mut App,
) -> Result<u64, Error> {
    let (editor, now) = editor_of(buffer, cx)?;
    if now != version {
        return Err(Error::Conflict(
            tr!(
                "workbench-extensions-bridge-stale-version",
                buffer = buffer.to_string(),
                now = now.to_string(),
                version = version.to_string()
            )
            .into(),
        ));
    }
    editor.update(cx, |view, cx| {
        let model = view.model_mut();
        model.sync_display();
        let mut buffer = model.buffer_mut();
        let base = buffer.snapshot();
        buffer
            .edit_from(&base, edits, origin)
            .map_err(|error| Error::Conflict(error.to_string()))?;
        drop(buffer);
        cx.notify();
        Ok(())
    })?;
    Ok(editor_of(buffer, cx)?.1)
}

/// Shows `proposal` in an editor of buffer `buffer`, beside any shown.
fn propose(buffer: u64, proposal: Proposal, cx: &mut App) -> Result<(), Error> {
    let (editor, _) = editor_of(buffer, cx)?;
    editor.update(cx, |view, cx| {
        let mut proposals = view.proposals().to_vec();
        proposals.push(Rc::new(RefCell::new(proposal.change)));
        view.set_proposals(proposals, cx);
    });
    Ok(())
}

/// What is open in the app as a plugin's language provider is asked ([`Bridge::plugin_open`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct Opened {
    /// The roots open in a window.
    pub(crate) roots: Vec<PathBuf>,
    /// The active window's root, if it has one.
    pub(crate) active: Option<PathBuf>,
    /// The files open in an editor, by path, each at its version now.
    pub(crate) files: Vec<(PathBuf, fe_lsp::external::ExternalOpen)>,
}

#[path = "plugin_lsp.rs"]
mod plugin_lsp;

#[cfg(test)]
#[path = "plugin_bridge_tests.rs"]
mod plugin_bridge_tests;

#[cfg(test)]
mod cancelled_handoff_tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// A background job's handoff, and the flag that stops the job.
    fn handoff() -> (Arc<Handoff<()>>, Arc<AtomicBool>) {
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stopped);
        let cancelled: Cancelled = Arc::new(move || flag.load(Ordering::SeqCst));
        let deadline = Instant::now() + Duration::from_secs(30);
        (Handoff::cancelled_by(deadline, Some(cancelled)), stopped)
    }

    #[test]
    fn a_job_stopped_before_the_main_thread_comes_to_its_handoff_never_starts() {
        // The job is stopped as its edit waits, and the main thread comes to the edit before
        // the job's wait has looked again: the edit doesn't run.
        let (handoff, stopped) = handoff();
        stopped.store(true, Ordering::SeqCst);
        assert!(!handoff.start(), "a stopped job's edit started");
        // The job's wait then gives up, the edit unrun.
        let flag = Arc::clone(&stopped);
        let stopped = move || flag.load(Ordering::SeqCst);
        assert!(handoff.wait_unless(Some(&stopped)).is_err());
    }

    #[test]
    fn a_job_not_stopped_starts_its_handoff() {
        let (handoff, _stopped) = handoff();
        assert!(handoff.start());
        handoff.finish(());
        assert!(handoff.wait_unless(None).is_ok());
    }
}
