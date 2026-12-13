//! The editor's events, sent to the plugins that subscribed to them
//! (kiln-plugin's [`events`](kiln_plugin::events)).
//!
//! - **What.** A buffer opened in a workbench, each change to its text (the
//!   edits as replaced ranges and inserted lengths, and the version after),
//!   its saves and its close, all named by the bridge's buffer ids
//!   ([`crate::plugin_bridge`]), a save naming the version it wrote; the
//!   focused buffer, that of the editor with keyboard focus in the active
//!   window, as it changes, none when focus leaves every buffer or the
//!   window; that editor's selection, as it changes; and each settings or
//!   extensions reload. A plugin loaded while
//!   buffers are open hears each as opened, and which has focus.
//! - **Where.** Each plugin has an [`Inbox`]: its [`EventQueue`], which
//!   takes only the kinds the plugin subscribed to, and a wake for its
//!   thread, which delivers what waits one event per call, between calls
//!   into it ([`crate::plugin_host`]).
//! - **Never waiting.** A push takes the queue's lock to queue the event
//!   and wakes the thread without waiting for it. A full queue drops into
//!   `lagged`, and a buffer's changes, the focus, each buffer's selection
//!   and reloads coalesce as they wait, as the queue does. Nothing here
//!   runs while no plugin is loaded: the buffers are followed only while
//!   one is.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc::SyncSender},
    time::Duration,
};

use fe_buffer::BufferEvent;
use fe_gpui::EditorView;
use gpui::{App, Entity, EntityId, Focusable as _, Global, Subscription, Task, WeakEntity};
use kiln_plugin::{
    bindings::kiln::extension::{
        events::{BufferOpened, BufferSaved, Event, EventKinds, SelectionChanged},
        types::Range,
    },
    events::{Change, Edit, EventQueue, HostEvent},
    limits::Limits,
    paths::{self, Rules},
    runner::Diagnostic,
};

use crate::{
    RootChanged, TrustChanged, Workbench, plugin_bridge, plugin_host::Work,
    project_panel::PanelEvent,
};

/// One plugin's end of the events. Clones share it.
#[derive(Clone)]
pub(crate) struct Inbox(Arc<Shared>);

struct Shared {
    queue: EventQueue,
    /// Wakes the plugin's thread to deliver what waits: none before it
    /// starts and once it's unloaded.
    wake: Mutex<Option<SyncSender<Work>>>,
    /// Tells the host the plugin stopped in an event's call; dropped once
    /// it's unloaded.
    stop: Mutex<Option<async_channel::Sender<Diagnostic>>>,
    stopped: async_channel::Receiver<Diagnostic>,
    /// Under test, while set, the plugin's thread delivers nothing.
    #[cfg(test)]
    held: std::sync::atomic::AtomicBool,
    /// Under test, each event delivered, with the thread it was delivered on.
    #[cfg(test)]
    delivered: Mutex<Vec<(String, Event)>>,
    /// Under test, each event the host pushed, whatever its kind.
    #[cfg(test)]
    pushed: Mutex<Vec<HostEvent>>,
}

impl Inbox {
    /// A plugin's, with a queue holding up to `limits.event_queue` events,
    /// subscribed to none.
    pub(crate) fn new(limits: &Limits) -> Self {
        let (stop, stopped) = async_channel::bounded(1);
        Self(Arc::new(Shared {
            queue: EventQueue::new(limits),
            wake: Mutex::new(None),
            stop: Mutex::new(Some(stop)),
            stopped,
            #[cfg(test)]
            held: Default::default(),
            #[cfg(test)]
            delivered: Default::default(),
            #[cfg(test)]
            pushed: Default::default(),
        }))
    }

    /// Has `wake` wake the plugin's thread from now on.
    pub(crate) fn set_wake(&self, wake: SyncSender<Work>) {
        *lock(&self.0.wake) = Some(wake);
    }

    /// Replaces the kinds of event the plugin receives.
    pub(crate) fn subscribe(&self, kinds: EventKinds) {
        self.0.queue.subscribe(kinds);
    }

    /// Queues `event` if the plugin subscribed to its kind, and wakes its
    /// thread if anything waits. It never waits on the plugin.
    fn push(&self, event: HostEvent) {
        #[cfg(test)]
        lock(&self.0.pushed).push(event.clone());
        self.0.queue.push(event);
        if self.0.queue.is_empty() {
            return;
        }
        if let Some(wake) = lock(&self.0.wake).as_ref() {
            // Full, a wake waits already, or the thread is in a call: it
            // delivers what waits once that's done.
            drop(wake.try_send(Work::Events));
        }
    }

    /// The next event to deliver, `lagged` first if any were dropped.
    pub(crate) fn pop(&self) -> Option<Event> {
        #[cfg(test)]
        while self.0.held.load(std::sync::atomic::Ordering::Acquire) && !self.is_closed() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.0.queue.pop()
    }

    /// The plugin stopped in an event's call, as `diagnostic` says: it's
    /// unloaded, and the host is told.
    pub(crate) fn stop(&self, diagnostic: Diagnostic) {
        let stop = lock(&self.0.stop).take();
        self.close();
        if let Some(stop) = stop {
            drop(stop.try_send(diagnostic));
        }
    }

    /// What the plugin stopped with, if it stops in an event's call: ends
    /// with nothing once it's unloaded otherwise.
    pub(crate) fn stopped(&self) -> async_channel::Receiver<Diagnostic> {
        self.0.stopped.clone()
    }

    /// The plugin is unloaded: its queue empties for good, and nothing
    /// wakes its thread.
    pub(crate) fn close(&self) {
        lock(&self.0.wake).take();
        lock(&self.0.stop).take();
        self.0.queue.close();
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.0.queue.is_closed()
    }

    /// How many events wait, not counting a `lagged` to come.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.queue.len()
    }

    /// Holds or lets go of the plugin's deliveries.
    #[cfg(test)]
    pub(crate) fn hold(&self, held: bool) {
        (self.0.held).store(held, std::sync::atomic::Ordering::Release);
    }

    /// Notes `event` delivered on this thread.
    #[cfg(test)]
    pub(crate) fn delivered(&self, event: Event) {
        let thread = std::thread::current().name().unwrap_or_default().to_owned();
        lock(&self.0.delivered).push((thread, event));
    }

    /// The events delivered so far, with the threads they were delivered on.
    #[cfg(test)]
    pub(crate) fn deliveries(&self) -> Vec<(String, Event)> {
        lock(&self.0.delivered).clone()
    }

    /// The events pushed so far, whatever their kind.
    #[cfg(test)]
    pub(crate) fn pushed(&self) -> Vec<HostEvent> {
        lock(&self.0.pushed).clone()
    }
}

/// The plugins' inboxes and what's followed for them.
#[derive(Default)]
struct PluginEvents {
    inboxes: Vec<Inbox>,
    /// The open buffers, while a plugin is loaded.
    buffers: HashMap<fe_buffer::BufferId, Watched>,
    /// The open editors, each observed for its changes and for focus
    /// coming and going: a tab shown takes focus.
    editors: HashMap<EntityId, [Subscription; 3]>,
    /// The focused buffer last sent: none while none was.
    focus: Option<u64>,
    /// The selection last sent: its buffer's id and its ranges.
    selection: Option<(u64, Vec<Range>)>,
}

impl Global for PluginEvents {}

/// What changes which buffers plugins reach, observed whether or not a
/// plugin takes events, as plugins' decorations and diagnostics follow it
/// too: each workbench window's root, its trust and the files in its root
/// changing (a symlink retargeted), and each open editor's file.
#[derive(Default)]
struct Reach {
    windows: HashMap<EntityId, FollowedWindow>,
    editors: HashMap<EntityId, Followed>,
    /// Checks every [`RECHECK`], from the first plugin loaded, for what
    /// nothing above tells of: a link on the way to an editor's file
    /// retargeted outside the root, or the root's own folders, or a change
    /// the watcher dropped.
    recheck: Option<Task<()>>,
}

/// How often what plugins reach is checked for a change nothing told of
/// ([`Reach::recheck`]). Their reads, edits, commands and events check it at
/// each call, so this bounds only how long a buffer that left keeps its
/// open event watch, decorations and diagnostics.
const RECHECK: Duration = Duration::from_secs(2);

/// A workbench window, followed for its root, its trust, and its project
/// panel's watcher batches: a symlink in the root retargeted changes where
/// its editors' files lead.
struct FollowedWindow {
    /// The project panel followed.
    panel: EntityId,
    _subscriptions: [Subscription; 3],
}

impl Global for Reach {}

/// An open editor, followed for its file.
struct Followed {
    _notified: Subscription,
    /// Its file when last seen: saved under another, its buffer may come
    /// into the workspace plugins reach, or leave it.
    path: Option<PathBuf>,
}

/// An open buffer, followed.
struct Watched {
    id: u64,
    /// Its changes and saves not yet sent.
    events: fe_buffer::Subscription,
    /// An editor of it, for its path.
    editor: WeakEntity<EditorView>,
}

/// Sends `inbox`'s plugin the editor's events from now on: first, each open
/// buffer as opened, and the focused one.
pub(crate) fn add(inbox: Inbox, cx: &mut App) {
    if inbox.is_closed() {
        return;
    }
    // What was followed for plugins all unloaded since is let go first.
    live(cx);
    follow(cx);
    let open = plugin_bridge::open_editors(cx);
    let mut seen = HashSet::new();
    for (id, version, editor) in open {
        if seen.insert(id) {
            inbox.push(HostEvent::BufferOpened(opened(id, version, &editor, cx)));
        }
    }
    let events = cx.default_global::<PluginEvents>();
    if let Some(focus) = events.focus {
        inbox.push(HostEvent::FocusChanged(Some(focus)));
    }
    events.inboxes.push(inbox);
}

/// The settings or the extensions reloaded.
pub(crate) fn config_reloaded(cx: &mut App) {
    if live(cx) {
        push(HostEvent::ConfigReloaded, cx);
    }
}

/// The open editors, the windows or the focus may have changed: buffers
/// opened and closed since, and the focus if it moved, are sent, and the
/// windows and editors opened since are followed for what plugins reach
/// ([`Reach`]).
pub(crate) fn sync(cx: &mut App) {
    observe_reach(cx);
    if live(cx) {
        follow(cx);
    }
}

/// Sends what changed in the buffers followed and wasn't sent yet: before
/// the bridge reads their versions, so that it counts each the events name.
pub(crate) fn catch_up(cx: &mut App) {
    if !live(cx) {
        return;
    }
    let followed: Vec<_> = cx
        .global::<PluginEvents>()
        .buffers
        .keys()
        .copied()
        .collect();
    for buffer in followed {
        drain(buffer, None, cx);
    }
}

/// Whether a plugin takes events. Once none does, nothing is followed.
fn live(cx: &mut App) -> bool {
    let Some(events) = cx.try_global::<PluginEvents>() else {
        return false;
    };
    if !events.inboxes.iter().any(Inbox::is_closed) {
        return !events.inboxes.is_empty();
    }
    let events = cx.global_mut::<PluginEvents>();
    events.inboxes.retain(|inbox| !inbox.is_closed());
    if events.inboxes.is_empty() {
        *events = PluginEvents::default();
    }
    !events.inboxes.is_empty()
}

fn push(event: HostEvent, cx: &App) {
    let Some(events) = cx.try_global::<PluginEvents>() else {
        return;
    };
    for inbox in &events.inboxes {
        inbox.push(event.clone());
    }
}

/// Catches up with the open editors: what changed in the buffers followed
/// is sent first, then each buffer opened as opened and each closed as
/// closed, the focus if it moved and the focused editor's selection.
fn follow(cx: &mut App) {
    observe_reach(cx);
    if cx.global::<Reach>().recheck.is_none() {
        let task = cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(RECHECK).await;
                cx.update(recheck);
            }
        });
        cx.global_mut::<Reach>().recheck = Some(task);
    }
    cx.default_global::<PluginEvents>();
    catch_up(cx);
    observe(cx);
    let open = plugin_bridge::open_editors(cx);
    let mut buffers = HashSet::new();
    for (id, version, editor) in &open {
        let buffer = editor.read(cx).model().buffer().id();
        buffers.insert(buffer);
        if let Some(watched) = cx.global_mut::<PluginEvents>().buffers.get_mut(&buffer) {
            if watched.id == *id {
                // Its editor closed, another still shows it.
                if watched.editor.upgrade().is_none() {
                    watched.editor = editor.downgrade();
                }
                continue;
            }
            // It left plugins' reach and came back since it was followed,
            // under a new id: closed, then opened anew.
            let events = cx.global_mut::<PluginEvents>();
            let gone = events.buffers.remove(&buffer).map(|watched| watched.id);
            if let Some(gone) = gone {
                if events.selection.as_ref().is_some_and(|(of, _)| *of == gone) {
                    events.selection = None;
                }
                push(HostEvent::BufferClosed(gone), cx);
            }
        }
        let subscription = editor.update(cx, |view, _| view.model_mut().buffer_mut().subscribe());
        let watched = Watched {
            id: *id,
            events: subscription,
            editor: editor.downgrade(),
        };
        cx.global_mut::<PluginEvents>()
            .buffers
            .insert(buffer, watched);
        push(
            HostEvent::BufferOpened(opened(*id, *version, editor, cx)),
            cx,
        );
    }
    let events = cx.global_mut::<PluginEvents>();
    let closed: Vec<u64> = (events.buffers)
        .extract_if(|buffer, _| !buffers.contains(buffer))
        .map(|(_, watched)| watched.id)
        .collect();
    for id in closed {
        let events = cx.global_mut::<PluginEvents>();
        if events.selection.as_ref().is_some_and(|(of, _)| *of == id) {
            events.selection = None;
        }
        push(HostEvent::BufferClosed(id), cx);
    }
    if let Some(focus) = focused(cx) {
        let focus = focus.and_then(|editor| {
            let buffer = editor.read(cx).model().buffer().id();
            Some(cx.global::<PluginEvents>().buffers.get(&buffer)?.id)
        });
        let events = cx.global_mut::<PluginEvents>();
        if events.focus != focus {
            events.focus = focus;
            push(HostEvent::FocusChanged(focus), cx);
        }
    }
    selection(cx);
}

/// Follows each workbench window and open editor not yet followed for what
/// plugins reach ([`Reach`]), and stops following those closed.
fn observe_reach(cx: &mut App) {
    let windows: Vec<_> = (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter_map(|window| window.entity(cx).ok())
        .collect();
    let editors: Vec<_> = (windows.iter())
        .flat_map(|workbench| workbench.read(cx).file_editors(cx))
        .collect();
    let open: HashSet<EntityId> = (windows.iter().map(Entity::entity_id))
        .chain(editors.iter().map(Entity::entity_id))
        .collect();
    let reach = cx.default_global::<Reach>();
    reach.windows.retain(|window, _| open.contains(window));
    reach.editors.retain(|editor, _| open.contains(editor));
    for workbench in windows {
        let panel = workbench.read(cx).panel().clone();
        let followed = cx.global::<Reach>().windows.get(&workbench.entity_id());
        if followed.is_some_and(|followed| followed.panel == panel.entity_id()) {
            continue;
        }
        let trust = cx.subscribe(&workbench, |_, _: &TrustChanged, cx| reach_changed(cx));
        let root = cx.subscribe(&workbench, |_, _: &RootChanged, cx| reach_changed(cx));
        let files = cx.subscribe(&panel, |_, event: &PanelEvent, cx| {
            if matches!(event, PanelEvent::FsChanged(_)) {
                reach_changed(cx);
            }
        });
        let window = FollowedWindow {
            panel: panel.entity_id(),
            _subscriptions: [trust, root, files],
        };
        (cx.global_mut::<Reach>().windows).insert(workbench.entity_id(), window);
    }
    for editor in editors {
        if cx
            .global::<Reach>()
            .editors
            .contains_key(&editor.entity_id())
        {
            continue;
        }
        let followed = Followed {
            _notified: cx.observe(&editor, |editor, cx| moved(&editor, cx)),
            path: editor.read(cx).model().path().map(ToOwned::to_owned),
        };
        (cx.global_mut::<Reach>().editors).insert(editor.entity_id(), followed);
    }
}

/// `editor` notified: saved under another file, its buffer may have come
/// into the workspace plugins reach, or left it.
fn moved(editor: &Entity<EditorView>, cx: &mut App) {
    let now = editor.read(cx).model().path();
    let Some(followed) =
        (cx.try_global::<Reach>()).and_then(|reach| reach.editors.get(&editor.entity_id()))
    else {
        return;
    };
    if followed.path.as_deref() == now {
        return;
    }
    let now = now.map(ToOwned::to_owned);
    if let Some(followed) = cx
        .global_mut::<Reach>()
        .editors
        .get_mut(&editor.entity_id())
    {
        followed.path = now;
    }
    reach_changed(cx);
}

/// Observes each workbench window's open editors not yet observed, and
/// stops observing those closed.
fn observe(cx: &mut App) {
    let windows: Vec<_> = (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .collect();
    let mut open = HashSet::new();
    for window in windows {
        let Ok(editors) = window.read(cx).map(|workbench| workbench.file_editors(cx)) else {
            continue;
        };
        for editor in editors {
            let observed = cx
                .global::<PluginEvents>()
                .editors
                .contains_key(&editor.entity_id());
            if observed {
                open.insert(editor.entity_id());
                continue;
            }
            // Off the frame that moved the focus.
            let focus = window.update(cx, |_, window, cx| {
                let handle = editor.focus_handle(cx);
                let gained = window.on_focus_in(&handle, cx, |_, cx| cx.defer(sync));
                let lost = window.on_focus_out(&handle, cx, |_, _, cx| cx.defer(sync));
                [gained, lost]
            });
            let Ok([gained, lost]) = focus else {
                continue;
            };
            let notified = cx.observe(&editor, |editor, cx| changed(&editor, cx));
            open.insert(editor.entity_id());
            (cx.global_mut::<PluginEvents>().editors)
                .insert(editor.entity_id(), [notified, gained, lost]);
        }
    }
    let events = cx.global_mut::<PluginEvents>();
    events.editors.retain(|editor, _| open.contains(editor));
}

/// `editor` notified: what changed in its buffer is sent, and its selection
/// if it has focus.
fn changed(editor: &Entity<EditorView>, cx: &mut App) {
    if !live(cx) {
        return;
    }
    let (buffer, path) = {
        let model = editor.read(cx).model();
        (model.buffer().id(), path_of(model))
    };
    drain(buffer, path, cx);
    selection(cx);
}

/// While a plugin is loaded, resyncs what plugins reach if it changed with
/// nothing telling of it ([`Reach::recheck`]).
fn recheck(cx: &mut App) {
    if live(cx) && plugin_bridge::reach_moved(cx) {
        reach_changed(cx);
    }
}

/// Which buffers plugins reach may have changed (a window's root or its
/// trust, or a buffer's file): after the update under way, those that came
/// into the workspace are sent as opened, those that left it as closed, and
/// plugins' decorations and diagnostics follow.
pub(crate) fn reach_changed(cx: &mut App) {
    cx.defer(sync);
    cx.defer(crate::plugin_paint::sync);
}

/// Sends what changed in followed buffer `buffer`, saved to `path` if it
/// was, or else to its editor's path.
fn drain(buffer: fe_buffer::BufferId, path: Option<String>, cx: &mut App) {
    let Some(watched) = cx.global::<PluginEvents>().buffers.get(&buffer) else {
        return;
    };
    let happened = watched.events.drain();
    if happened.is_empty() {
        return;
    }
    // Its id gone, or another since (it left plugins' reach): what happened
    // is told of by its close, and its opening anew, which are due.
    if plugin_bridge::id(buffer, cx) != Some(watched.id) {
        reach_changed(cx);
        return;
    }
    let editor = watched.editor.clone();
    let snapshot = editor
        .upgrade()
        .map(|editor| editor.read(cx).model().buffer().snapshot());
    for event in happened {
        match event {
            BufferEvent::Edited { to, edits, .. } => {
                let Some((id, version)) = plugin_bridge::advance(buffer, to, snapshot.as_ref(), cx)
                else {
                    continue;
                };
                let edits = (edits.iter())
                    .map(|edit| Edit {
                        replaced: range(&edit.old),
                        inserted: edit.new.len() as u64,
                    })
                    .collect();
                let change = Change {
                    buffer: id,
                    version,
                    edits,
                };
                push(HostEvent::BufferChanged(change), cx);
            }
            BufferEvent::Saved { version } => {
                // Saved once more typing had moved it on: the version the
                // text it wrote had then.
                let Some((id, version)) =
                    plugin_bridge::advance(buffer, version, snapshot.as_ref(), cx)
                else {
                    log::debug!(
                        "a save of buffer {buffer:?} names a version plugins never had, \
                         or one they no longer reach"
                    );
                    continue;
                };
                let path = path.clone().or_else(|| {
                    let editor = editor.upgrade()?;
                    path_of(editor.read(cx).model())
                });
                let Some(path) = path else {
                    continue;
                };
                let saved = BufferSaved {
                    buffer: id,
                    version,
                    path,
                };
                push(HostEvent::BufferSaved(saved), cx);
            }
        }
    }
}

/// Sends the focused editor's selection, if it moved since it was last
/// sent. Not while the editor is behind its buffer: it notifies again once
/// it catches up.
fn selection(cx: &mut App) {
    let Some(Some(editor)) = focused(cx) else {
        return;
    };
    let (buffer, version, ranges) = {
        let model = editor.read(cx).model();
        let version = model.buffer().version();
        if model.snapshot().version() != version {
            return;
        }
        // One per cursor, the newest last.
        let primary = model.primary_selection();
        let mut ranges: Vec<Range> = (model.selections().into_iter())
            .filter(|selection| *selection != primary)
            .map(|selection| range(&selection.range))
            .collect();
        ranges.push(range(&primary.range));
        (model.buffer().id(), version, ranges)
    };
    let watched = cx.global::<PluginEvents>().buffers.get(&buffer);
    if watched.is_none_or(|watched| plugin_bridge::id(buffer, cx) != Some(watched.id)) {
        return;
    }
    // Its changes not yet sent go first, each counted at its own version:
    // another editor's notification can bring it here.
    drain(buffer, None, cx);
    let Some((id, version)) = plugin_bridge::advance(buffer, version, None, cx) else {
        return;
    };
    let events = cx.global_mut::<PluginEvents>();
    if events.selection.as_ref() == Some(&(id, ranges.clone())) {
        return;
    }
    events.selection = Some((id, ranges.clone()));
    let selection = SelectionChanged {
        buffer: id,
        version,
        ranges,
    };
    push(HostEvent::SelectionChanged(selection), cx);
}

/// The editor with keyboard focus: one of the active workbench window's
/// open editors, or none, focus being elsewhere or no workbench window
/// active. None at all while the active window can't be asked: it's being
/// updated.
fn focused(cx: &mut App) -> Option<Option<Entity<EditorView>>> {
    let Some(window) = (cx.active_window()).and_then(|window| window.downcast::<Workbench>())
    else {
        return Some(None);
    };
    let editors = window.read(cx).ok()?.file_editors(cx);
    let found = window.update(cx, |_, window, cx| {
        (editors.into_iter()).find(|editor| editor.focus_handle(cx).contains_focused(window, cx))
    });
    found.ok()
}

/// Buffer `id`, at plugin version `version`, as `editor` shows it.
fn opened(id: u64, version: u64, editor: &Entity<EditorView>, cx: &App) -> BufferOpened {
    let view = editor.read(cx);
    BufferOpened {
        buffer: id,
        version,
        path: path_of(view.model()),
        language: (view.syntax()).map(|syntax| syntax.language().name().to_owned()),
    }
}

/// `model`'s path as plugins see it, its guest path (`kiln_plugin::paths`):
/// `/C:/…` on Windows. None for one that has none, such as a network share's
/// or one that isn't UTF-8, so that no host path reaches a plugin: its open
/// names no path, and its saves aren't sent.
fn path_of(model: &fe_editor::EditorModel) -> Option<String> {
    let path = model.path()?.to_str()?;
    paths::guest(path, Rules::HOST)
}

fn range(range: &std::ops::Range<usize>) -> Range {
    Range {
        start: range.start as u64,
        end: range.end as u64,
    }
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "plugin_events_tests.rs"]
mod plugin_events_tests;
