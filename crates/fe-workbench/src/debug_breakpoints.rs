//! The breakpoint store (docs/decisions/r1b9dw3g0g-debugger.md §5, card
//! D5): every breakpoint of a project, kept on its code as the user edits
//! and persisted in the state directory.
//!
//! - **Per root.** One [`BreakpointStore`] per canonical root, shared by
//!   every window on it ([`BreakpointStore::for_root`]), so two windows
//!   never write one file with different sets.
//! - **On their lines.** [`crate::line_marks`] keeps them on their code:
//!   each has its line in the file on disk, which is what's persisted, and
//!   a row in each open buffer of the file, anchored there and moved by a
//!   line diff where an edit replaced rows; a save makes the rows of the
//!   text saved the lines on disk. Two that land on one row show as one,
//!   the first; a save of that text merges them, its settings kept. A
//!   session reads the lines on disk ([`BreakpointStore::enabled`]), the
//!   gutter a buffer's rows.
//! - **Persistence.** `<state dir>/debug/<layout_key(root)>.json`
//!   ([`state_file`]), a `breakpoints` list and a `watches` list. The store
//!   writes `watches` back as it read it, whatever it holds, until the
//!   Watch view (D9) sets its expressions
//!   ([`BreakpointStore::set_watch_expressions`]), and keeps any other key
//!   too. It's written when the set or
//!   the lines on disk change: [`WRITE_REST`] after the last change,
//!   through a temporary file renamed over the old one, off the UI thread
//!   and in order. A write that fails is tried again with the next change
//!   (sooner if changes came while it ran) and at quit, which writes
//!   anything not written yet. A file that can't
//!   be read is said and left as it is until the next change replaces it.
//!   Breakpoints are the user's state, not the project's, so nothing goes
//!   in `.tenmoku/`.
//!
//! Each window's [`init`] hook hands its file editors (tabs and diff
//! views' working sides) to its root's store as they open and close, so
//! the store needs no call from the workbench.
//!
//! Its users: the gutter (D6) reads [`BreakpointStore::breakpoints_in`]
//! and toggles rows; a session (D7) sends [`BreakpointStore::enabled`]
//! per file in `setBreakpoints` on [`BreakpointEvent::Changed`] and
//! [`BreakpointEvent::Saved`]; the commands (D8) call the rest.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use fe_buffer::BufferId;
pub use fe_dap::Breakpoint;
use fe_gpui::EditorView;
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global, Subscription, Task,
    WeakEntity,
};
use kiln_core::platform::{WriteOptions, write_atomic};
use kiln_l10n::{tr, verbatim};
use serde_json::{Map, Value};

use crate::{
    Workbench,
    line_marks::{LineMarkHost, LineMarks},
};

/// How long after the last change the state file is written.
pub const WRITE_REST: Duration = Duration::from_millis(500);

/// The state file of the project at the canonical `root`, under
/// `state_dir`: `debug/<layout_key(root)>.json`.
pub fn state_file(state_dir: &Path, root: &Path) -> PathBuf {
    let mut name = kiln::core::layout::layout_key(root);
    name.push_str(verbatim!(".json"));
    state_dir.join("debug").join(name)
}

/// Where the state files go, if not under the user's state directory.
struct StateDir(Option<PathBuf>);

impl Global for StateDir {}

/// Keeps the state files under `dir` from now on, or nowhere for `None`.
#[cfg(test)]
pub(crate) fn set_state_dir(cx: &mut App, dir: Option<PathBuf>) {
    cx.set_global(StateDir(dir));
}

/// The state directory set, or the user's. Under test, none unless set,
/// so no test touches the user's.
fn state_dir(cx: &App) -> Option<PathBuf> {
    match cx.try_global::<StateDir>() {
        Some(StateDir(dir)) => dir.clone(),
        None if cfg!(test) => None,
        None => fe_config::paths::state_dir(),
    }
}

/// The stores by canonical root, kept for the app's life. The only strong
/// handles to them are here and with callers: a window holds its store
/// weakly, as a closure outliving the app (a test app's observers) would
/// leak it.
#[derive(Default)]
struct Stores(HashMap<PathBuf, Entity<BreakpointStore>>);

impl Global for Stores {}

/// `path` with its symlinks resolved; for a file that's gone or not there
/// yet, its directory's, so it keys and writes (relative to the root) as
/// it would if it were there: a root reached through a symlink (macOS's
/// `/var`, say) resolves to where it is, and so must its missing files.
fn canonical(path: &Path) -> PathBuf {
    crate::disk_sync::canonicalize(path)
}

/// A breakpoint shown in a buffer ([`BreakpointStore::placements_in`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// Its row in the buffer, from 0.
    pub row: u32,
    /// Its line on disk, from 1, which a session sends.
    pub line: u32,
    pub enabled: bool,
}

/// What a store tells as its breakpoints change, naming the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BreakpointEvent {
    /// The file's set changed through the store: one was added, removed,
    /// enabled or disabled. A session sends the file's set again.
    Changed(PathBuf),
    /// Edits moved the file's breakpoints in a buffer, or showed two as
    /// one. Not sent: the running program doesn't match unsaved text.
    Moved(PathBuf),
    /// A save or a reload of the file moved its lines on disk: a session
    /// sends the file's set again.
    Saved(PathBuf),
}

/// A breakpoint's settings, kept on its line by [`LineMarks`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Settings {
    enabled: bool,
    condition: Option<String>,
    hit_condition: Option<String>,
    log_message: Option<String>,
}

impl Settings {
    fn of(breakpoint: &Breakpoint) -> Self {
        Settings {
            enabled: breakpoint.enabled,
            condition: breakpoint.condition.clone(),
            hit_condition: breakpoint.hit_condition.clone(),
            log_message: breakpoint.log_message.clone(),
        }
    }

    /// A new breakpoint's.
    fn new() -> Self {
        Settings::of(&Breakpoint::new("", 1))
    }

    /// As a breakpoint on `row` (from 0) of `path`.
    fn breakpoint(&self, path: PathBuf, row: u32) -> Breakpoint {
        Breakpoint {
            path,
            line: row + 1,
            enabled: self.enabled,
            condition: self.condition.clone(),
            hit_condition: self.hit_condition.clone(),
            log_message: self.log_message.clone(),
        }
    }
}

/// The writes of a state file, in order: each has a number, and one
/// older than the last written is dropped.
#[derive(Default)]
struct Writes {
    next: AtomicU64,
    written: Mutex<u64>,
}

impl Writes {
    fn number(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Writes `bytes` to `path` as write `number`, unless a later one is
    /// already written.
    fn write(&self, number: u64, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if *written > number {
            return Ok(());
        }
        write_atomically(path, bytes)?;
        *written = number;
        Ok(())
    }
}

/// Writes `path` through a temporary file beside it, synced and then
/// renamed over it, making its folder first.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic(
        path,
        bytes,
        WriteOptions {
            create_dirs: true,
            ..WriteOptions::default()
        },
    )
}

/// A project's breakpoints: see the [module](self).
pub struct BreakpointStore {
    /// Every file's breakpoints, on their lines, and the root, canonical.
    marks: LineMarks<Settings>,
    /// The state file, if there's a state directory.
    file: Option<PathBuf>,
    /// The state file's `watches`, as read.
    watches: Option<Value>,
    /// The state file's other keys, as read.
    other: Map<String, Value>,
    /// Changes to what the state file holds, counted.
    changes: u64,
    /// The count of changes the state file holds, as far as known.
    written: u64,
    /// When the set last changed, so a write waits out the rest after it.
    changed_at: Instant,
    writer: Option<Task<()>>,
    writes: Arc<Writes>,
    /// Holds the next write until sent.
    #[cfg(test)]
    write_gate: Option<futures::channel::oneshot::Receiver<()>>,
    _quit: Subscription,
}

impl EventEmitter<BreakpointEvent> for BreakpointStore {}

impl LineMarkHost for BreakpointStore {
    type Payload = Settings;

    fn line_marks(&mut self) -> &mut LineMarks<Settings> {
        &mut self.marks
    }

    fn marks_moved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        cx.emit(BreakpointEvent::Moved(path));
        cx.notify();
    }

    fn marks_saved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.schedule_write(cx);
        cx.emit(BreakpointEvent::Saved(path));
    }
}

impl BreakpointStore {
    /// The store of the project at `root`, shared by every window on it,
    /// reading its state file the first time.
    pub fn for_root(root: &Path, cx: &mut App) -> Entity<BreakpointStore> {
        let root = canonical(root);
        if let Some(store) = (cx.try_global::<Stores>()).and_then(|stores| stores.0.get(&root)) {
            return store.clone();
        }
        let store = cx.new(|cx| BreakpointStore::load(root.clone(), cx));
        cx.default_global::<Stores>().0.insert(root, store.clone());
        store
    }

    fn load(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let file = state_dir(cx).map(|dir| state_file(&dir, &root));
        let quit = cx.on_app_quit(|store, _| store.write_at_quit());
        let mut store = BreakpointStore {
            marks: LineMarks::new(root),
            file,
            watches: None,
            other: Map::new(),
            changes: 0,
            written: 0,
            changed_at: cx.background_executor().now(),
            writer: None,
            writes: Arc::default(),
            #[cfg(test)]
            write_gate: None,
            _quit: quit,
        };
        // One small file, read once per root before any editor opens a
        // file in it, so nothing done meanwhile has to be merged with it.
        if let Some(path) = store.file.clone() {
            let read = match fs::read(&path) {
                Ok(bytes) => store.read(&bytes),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.to_string()),
            };
            if let Err(error) = read {
                let file = path.display().to_string();
                let message = tr!(
                    "workbench-debug-breakpoints-unreadable",
                    file = file,
                    error = error
                );
                Workbench::notify(cx, log::Level::Warn, message.to_string(), None);
            }
        }
        store
    }

    /// Takes in a state file's contents.
    fn read(&mut self, bytes: &[u8]) -> Result<(), String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let Value::Object(mut map) = value else {
            return Err(tr!("workbench-debug-breakpoints-not-an-object").to_string());
        };
        let breakpoints = map.remove("breakpoints");
        self.watches = map.remove("watches");
        self.other = map;
        let Some(Value::Array(breakpoints)) = breakpoints else {
            return Ok(());
        };
        for value in breakpoints {
            let breakpoint = match serde_json::from_value::<Breakpoint>(value) {
                Ok(breakpoint) if breakpoint.line > 0 => breakpoint,
                Ok(_) => {
                    log::warn!("breakpoints: a breakpoint on line 0, dropped");
                    continue;
                }
                Err(error) => {
                    log::warn!("breakpoints: an unreadable breakpoint, dropped: {error}");
                    continue;
                }
            };
            let row = breakpoint.line - 1;
            self.marks
                .add_on_disk(&breakpoint.path, row, Settings::of(&breakpoint));
        }
        Ok(())
    }

    /// The project's root, canonical.
    pub fn root(&self) -> &Path {
        self.marks.root()
    }

    /// The breakpoints of the file at `path`, by line: as of the last
    /// version seen of its first open buffer, or on disk if it isn't open.
    pub fn breakpoints(&self, path: &Path) -> Vec<Breakpoint> {
        self.shown(path, None)
    }

    /// The breakpoints of the file at `path` in the open buffer `buffer`
    /// (an editor's), by line, or on disk if that isn't open.
    pub fn breakpoints_in(&self, path: &Path, buffer: BufferId) -> Vec<Breakpoint> {
        self.shown(path, Some(buffer))
    }

    fn shown(&self, path: &Path, buffer: Option<BufferId>) -> Vec<Breakpoint> {
        let path = self.marks.key(path);
        (self.marks.shown(&path, buffer).into_iter())
            .map(|(row, mark)| mark.payload.breakpoint(path.clone(), row))
            .collect()
    }

    /// The breakpoints of the file at `path` in the open buffer `buffer`
    /// (or on disk if that isn't open), as [`BreakpointStore::breakpoints_in`]
    /// shows them, each with the line on disk a session sends it on: what
    /// the session's verification of it is keyed by.
    pub fn placements_in(&self, path: &Path, buffer: BufferId) -> Vec<Placement> {
        (self.marks.shown(path, Some(buffer)).into_iter())
            .map(|(row, mark)| Placement {
                row,
                line: mark.disk + 1,
                enabled: mark.payload.enabled,
            })
            .collect()
    }

    /// Where `lines` (from 1) of the file at `path` on disk are in the open
    /// buffer `buffer`, as rows from 0, as the store places breakpoints:
    /// by the buffer's text against the file's on disk. Not open there,
    /// the lines' own rows.
    pub fn rows_of_lines(&self, path: &Path, buffer: BufferId, lines: &[u32]) -> Vec<u32> {
        let disk: Vec<u32> = lines.iter().map(|line| line.saturating_sub(1)).collect();
        self.marks.rows_of_disk(path, buffer, &disk)
    }

    /// Where `rows` (from 0) of the open buffer `buffer` of the file at
    /// `path` are in the file on disk, as lines from 1, as the store places
    /// a breakpoint added on them: the lines a session sends them on. Not
    /// open there, the rows' own lines.
    pub fn lines_on_disk_in(&self, path: &Path, buffer: BufferId, rows: &[u32]) -> Vec<u32> {
        (self.marks.disk_of_rows(path, buffer, rows).into_iter())
            .map(|row| row + 1)
            .collect()
    }

    /// The breakpoints of the file at `path` by their lines on disk, as
    /// last saved, whatever buffers of it hold unsaved.
    pub fn on_disk(&self, path: &Path) -> Vec<Breakpoint> {
        let path = self.marks.key(path);
        (self.marks.on_disk(&path).into_iter())
            .map(|(row, mark)| mark.payload.breakpoint(path.clone(), row))
            .collect()
    }

    /// The enabled breakpoints of the file at `path`, by line on disk:
    /// the set a session sends for it in `setBreakpoints`, which the
    /// running program's lines match.
    pub fn enabled(&self, path: &Path) -> Vec<Breakpoint> {
        let mut breakpoints = self.on_disk(path);
        breakpoints.retain(|breakpoint| breakpoint.enabled);
        breakpoints
    }

    /// Every breakpoint, by file and line on disk.
    pub fn all(&self) -> Vec<Breakpoint> {
        (self.marks.paths())
            .flat_map(|path| self.on_disk(path))
            .collect()
    }

    /// The files with breakpoints, in order.
    pub fn files(&self) -> Vec<PathBuf> {
        self.marks.files()
    }

    /// The state file's `watches`, as read and written back.
    pub fn watches(&self) -> Option<&Value> {
        self.watches.as_ref()
    }

    /// The Watch view's expressions (D9): the state file's `watches`, those
    /// of them that are strings, in order.
    pub fn watch_expressions(&self) -> Vec<String> {
        match &self.watches {
            Some(Value::Array(watches)) => (watches.iter())
                .filter_map(|watch| watch.as_str().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Makes `expressions` the Watch view's, written to the state file's
    /// `watches` as a list of strings once changes rest, as the
    /// breakpoints are.
    pub fn set_watch_expressions(&mut self, expressions: Vec<String>, cx: &mut Context<Self>) {
        if self.watch_expressions() == expressions && self.watches.is_some() {
            return;
        }
        self.watches = Some(Value::Array(
            expressions.into_iter().map(Value::String).collect(),
        ));
        self.schedule_write(cx);
        cx.notify();
    }

    /// Adds a breakpoint on `row` (from 0) of the file at `path`, or
    /// removes the one there, in its first open buffer or on disk.
    /// Returns whether one was added. While the file is open, a row past
    /// its end is its last.
    pub fn toggle(&mut self, path: &Path, row: u32, cx: &mut Context<Self>) -> bool {
        self.toggle_at(path, None, row, cx)
    }

    /// [`BreakpointStore::toggle`] on `row` of the open buffer `buffer`.
    pub fn toggle_in(
        &mut self,
        path: &Path,
        buffer: BufferId,
        row: u32,
        cx: &mut Context<Self>,
    ) -> bool {
        self.toggle_at(path, Some(buffer), row, cx)
    }

    fn toggle_at(
        &mut self,
        path: &Path,
        buffer: Option<BufferId>,
        row: u32,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = self.marks.key(path);
        let added = self.marks.toggle(&path, buffer, row, Settings::new);
        self.changed(path, cx);
        added
    }

    /// Enables or disables the breakpoint on `row` (from 0) of the file at
    /// `path`, in its first open buffer or on disk. Returns whether
    /// there's one there that wasn't so already.
    pub fn set_enabled(
        &mut self,
        path: &Path,
        row: u32,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.set_enabled_at(path, None, row, enabled, cx)
    }

    /// [`BreakpointStore::set_enabled`] on `row` of the open buffer
    /// `buffer`.
    pub fn set_enabled_in(
        &mut self,
        path: &Path,
        buffer: BufferId,
        row: u32,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.set_enabled_at(path, Some(buffer), row, enabled, cx)
    }

    fn set_enabled_at(
        &mut self,
        path: &Path,
        buffer: Option<BufferId>,
        row: u32,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = self.marks.key(path);
        // Every one shown as this one, so they agree if they part again.
        let changed = self.marks.change_on(&path, buffer, row, |settings| {
            let changed = settings.enabled != enabled;
            settings.enabled = enabled;
            changed
        });
        if changed {
            self.changed(path, cx);
        }
        changed
    }

    /// Removes the breakpoint on `row` (from 0) of the file at `path`, in
    /// its first open buffer or on disk. Returns whether there was one.
    pub fn remove(&mut self, path: &Path, row: u32, cx: &mut Context<Self>) -> bool {
        self.remove_at(path, None, row, cx)
    }

    /// [`BreakpointStore::remove`] on `row` of the open buffer `buffer`.
    pub fn remove_in(
        &mut self,
        path: &Path,
        buffer: BufferId,
        row: u32,
        cx: &mut Context<Self>,
    ) -> bool {
        self.remove_at(path, Some(buffer), row, cx)
    }

    fn remove_at(
        &mut self,
        path: &Path,
        buffer: Option<BufferId>,
        row: u32,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = self.marks.key(path);
        if !self.marks.remove_on(&path, buffer, row) {
            return false;
        }
        self.changed(path, cx);
        true
    }

    /// Removes every breakpoint.
    pub fn remove_all(&mut self, cx: &mut Context<Self>) {
        for path in self.marks.clear() {
            self.changed(path, cx);
        }
    }

    /// The set of the file at `path` changed through the store.
    fn changed(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.marks.forget_unused(&path);
        self.schedule_write(cx);
        cx.emit(BreakpointEvent::Changed(path));
        cx.notify();
    }

    /// Has the state file written once changes rest.
    fn schedule_write(&mut self, cx: &mut Context<Self>) {
        self.changes += 1;
        self.changed_at = cx.background_executor().now();
        if self.writer.is_some() {
            return;
        }
        self.writer = Some(cx.spawn(async move |store, cx| {
            loop {
                let Ok(due) = store.read_with(cx, |store, _| store.changed_at + WRITE_REST) else {
                    return;
                };
                let now = cx.background_executor().now();
                if due > now {
                    cx.background_executor().timer(due - now).await;
                    continue;
                }
                let Ok((changes, write)) =
                    store.update(cx, |store, _| (store.changes, store.take_write()))
                else {
                    return;
                };
                let result = match write {
                    Some(write) => cx.background_spawn(write).await,
                    None => Ok(()),
                };
                let written = result.is_ok();
                if let Err(error) = result {
                    let error = error.to_string();
                    cx.update(|cx| {
                        let message = tr!("workbench-debug-breakpoints-save-failed", error = error);
                        Workbench::notify(cx, log::Level::Error, message.to_string(), None);
                    });
                }
                // Failed: tried again for changes made since the one tried,
                // else by the next change, or at quit.
                let again = store.update(cx, |store, _| {
                    if written {
                        store.written = store.written.max(changes);
                    }
                    let again =
                        store.written < store.changes && (written || store.changes > changes);
                    if !again {
                        store.writer = None;
                    }
                    again
                });
                if !matches!(again, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// Holds the next write of the state file until the sender sends, or
    /// goes.
    #[cfg(test)]
    pub(crate) fn hold_next_write(&mut self) -> futures::channel::oneshot::Sender<()> {
        let (send, receive) = futures::channel::oneshot::channel();
        self.write_gate = Some(receive);
        send
    }

    /// The write of the state file as it is now, if there's a file.
    fn take_write(&mut self) -> Option<impl Future<Output = io::Result<()>> + use<>> {
        let path = self.file.clone()?;
        let bytes = self.contents();
        let (writes, number) = (self.writes.clone(), self.writes.number());
        #[cfg(test)]
        let gate = self.write_gate.take();
        Some(async move {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            writes.write(number, &path, &bytes)
        })
    }

    /// At quit: writes what isn't known written, a write still running or
    /// one that failed included. Numbered after any running, so it lands
    /// last.
    fn write_at_quit(&mut self) -> impl Future<Output = ()> + use<> {
        let write = (self.written < self.changes)
            .then(|| self.take_write())
            .flatten();
        async move {
            if let Some(write) = write
                && let Err(error) = write.await
            {
                log::error!("breakpoints: can't save at quit: {error}");
            }
        }
    }

    /// The state file's contents: the lines on disk.
    fn contents(&self) -> Vec<u8> {
        let mut map = self.other.clone();
        let mut breakpoints = Vec::new();
        let root = self.marks.root();
        for path in self.marks.paths() {
            let shown = path.strip_prefix(root).unwrap_or(path).to_owned();
            for (row, mark) in self.marks.on_disk(path) {
                match serde_json::to_value(mark.payload.breakpoint(shown.clone(), row)) {
                    Ok(value) => breakpoints.push(value),
                    // A path JSON can't hold: not UTF-8.
                    Err(error) => log::warn!("breakpoints: {} not kept: {error}", path.display()),
                }
            }
        }
        map.insert("breakpoints".into(), Value::Array(breakpoints));
        let watches = (self.watches.clone()).unwrap_or_else(|| Value::Array(Vec::new()));
        map.insert("watches".into(), watches);
        let mut bytes = serde_json::to_vec_pretty(&Value::Object(map)).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    /// Follows `editor`'s file from now on, placing its breakpoints in
    /// its buffer if it's the first editor of that buffer.
    pub(crate) fn attach(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        self.attach_editor(editor, cx);
    }

    /// Stops following `editor`'s file.
    pub(crate) fn detach(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        self.detach_editor(editor, cx);
    }
}

impl Workbench {
    /// The breakpoint store of the workbench's root, if it has one.
    pub fn breakpoint_store(&self, cx: &mut App) -> Option<Entity<BreakpointStore>> {
        let root = self.root()?.to_owned();
        Some(BreakpointStore::for_root(&root, cx))
    }
}

/// A window's part: the root it handed editors to the store of, and the
/// editors it handed.
#[derive(Default)]
struct Handed {
    root: Option<PathBuf>,
    store: Option<WeakEntity<BreakpointStore>>,
    editors: HashMap<EntityId, WeakEntity<EditorView>>,
}

/// Hands each window's file editors to its root's store as they open,
/// and takes them back as they close or the root changes.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workbench: &mut Workbench, window, cx| {
        if window.is_none() {
            return;
        }
        let handed = Rc::new(RefCell::new(Handed::default()));
        cx.observe_self({
            let handed = handed.clone();
            move |workbench, cx| hand(workbench, &handed, cx)
        })
        .detach();
        hand(workbench, &handed, cx);
    })
    .detach();
}

fn hand(workbench: &mut Workbench, handed: &Rc<RefCell<Handed>>, cx: &mut Context<Workbench>) {
    let Ok(mut handed) = handed.try_borrow_mut() else {
        return;
    };
    let root = workbench.root().map(Path::to_owned);
    if root != handed.root {
        if let Some(store) = handed.store.take().and_then(|store| store.upgrade()) {
            let editors = std::mem::take(&mut handed.editors);
            for editor in editors.values().filter_map(WeakEntity::upgrade) {
                store.update(cx, |store, cx| store.detach(&editor, cx));
            }
        }
        handed.store = root
            .as_deref()
            .map(|root| BreakpointStore::for_root(root, cx).downgrade());
        handed.root = root;
    }
    let Some(store) = handed.store.as_ref().and_then(WeakEntity::upgrade) else {
        return;
    };
    let editors = workbench.file_editors(cx);
    let gone: Vec<EntityId> = (handed.editors.keys())
        .filter(|id| !editors.iter().any(|editor| editor.entity_id() == **id))
        .copied()
        .collect();
    for id in gone {
        if let Some(editor) = handed
            .editors
            .remove(&id)
            .and_then(|editor| editor.upgrade())
        {
            store.update(cx, |store, cx| store.detach(&editor, cx));
        }
    }
    for editor in editors {
        if handed.editors.contains_key(&editor.entity_id()) {
            continue;
        }
        handed
            .editors
            .insert(editor.entity_id(), editor.downgrade());
        store.update(cx, |store, cx| store.attach(&editor, cx));
    }
}
