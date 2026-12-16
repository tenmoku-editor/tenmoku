//! Bookmarks (T2324, card 2): lines of the project's files the user marked,
//! optionally named, shown in the gutter and saved per project. They are
//! not vim's marks: they add no letters and leave `m`, `'` and `:marks`
//! alone.
//!
//! - **Per root.** One [`BookmarkStore`] per canonical root, shared by
//!   every window on it ([`BookmarkStore::for_root`]), as the breakpoint
//!   store is.
//! - **On their lines.** [`crate::line_marks`] keeps them on their code
//!   exactly as it keeps breakpoints: a line in the file on disk, which is
//!   what's saved, and a row in each open buffer of it, moved by its edits;
//!   a save makes the rows the lines on disk, and closing without saving
//!   leaves the lines as they were. A bookmark's `text` is its line's,
//!   trimmed, as it was set or last saved, for lists to show.
//! - **Persistence.** `<state dir>/bookmarks/<layout_key(root)>.json`
//!   ([`state_file`]), a `bookmarks` list, written atomically off the UI
//!   thread whenever the set or the lines on disk change, and at quit if a
//!   write is still running. A file deleted on disk keeps its bookmarks,
//!   [`Bookmark::missing`], until they're cleared; renames aren't followed.
//! - **Commands** (`bookmarks.*`, on [`Workbench`]): Toggle Bookmark on
//!   each caret's row, Add Named Bookmark… (a name prompt; on a bookmarked
//!   row it renames, and no name makes it unnamed), Clear Bookmarks in
//!   File, and Clear All Bookmarks, which asks first. Only a file in the
//!   project folder can be bookmarked: untitled files, files outside the
//!   root, windows with no root and remote windows get a message instead.
//!   Next Bookmark and Previous Bookmark go from the caret's line to the
//!   next or previous bookmark in path then line order, wrapping, opening
//!   a file that isn't open and passing over one gone from the disk (T2522);
//!   Go to Bookmark… is [`crate::bookmarks_picker`].
//! - **The gutter.** Each file editor shows its buffer's bookmarks as
//!   [`LaneGlyphKind::Bookmark`] glyphs in the breakpoint lane, labelled
//!   "Bookmark: <name>" or "Bookmark", with no click action: a click there
//!   still toggles a breakpoint, and a breakpoint on the row draws instead.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use fe_buffer::{BufferId, Text, Version};
use fe_gpui::{EditorView, LaneGlyph, LaneGlyphKind};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, EventEmitter, FocusHandle, Global,
    IntoElement as _, ParentElement as _, PromptButton, PromptLevel, SharedString, Styled as _,
    Subscription, Task, WeakEntity, Window, div,
};
use kiln_core::platform::{WriteOptions, write_atomic};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::ModalId;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    Workbench,
    line_marks::{LineMarkHost, LineMarks},
    picker::{Picker, PickerDelegate},
    workbench::toast::Toast,
};

/// The name prompt's name in the modal layer.
pub(crate) const NAME_PROMPT: ModalId = ModalId("bookmark-name");

/// The state file of the project at the canonical `root`, under
/// `state_dir`: `bookmarks/<layout_key(root)>.json`.
pub fn state_file(state_dir: &Path, root: &Path) -> PathBuf {
    let mut name = kiln::core::layout::layout_key(root);
    name.push_str(verbatim!(".json"));
    state_dir.join("bookmarks").join(name)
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

/// The stores by canonical root, kept for the app's life.
#[derive(Default)]
struct Stores(HashMap<PathBuf, Entity<BookmarkStore>>);

impl Global for Stores {}

/// A bookmark, as listed and saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    /// Its file, relative to the root.
    pub path: PathBuf,
    /// Its line, from 1: on disk, or in a buffer where it says so.
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its line's text, trimmed, as set or last saved.
    #[serde(default)]
    pub text: String,
    /// Whether its file is gone from the disk. Not saved.
    #[serde(skip)]
    pub missing: bool,
    /// Which bookmark it is, while the app runs, wherever its line moves:
    /// what [`BookmarkStore::rename`] and [`BookmarkStore::remove`] take.
    /// Not saved.
    #[serde(skip)]
    pub id: u64,
}

impl Bookmark {
    /// Its tooltip and accessible name in the gutter.
    pub fn label(&self) -> SharedString {
        match &self.name {
            Some(name) => tr!("workbench-bookmarks-glyph-named", name = name.as_str()),
            None => tr!("workbench-bookmarks-glyph"),
        }
    }
}

/// What a store tells as its bookmarks change, naming the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookmarkEvent {
    /// The file's set changed through the store, or a save or reload moved
    /// its lines on disk.
    Changed(PathBuf),
    /// Edits moved the file's bookmarks in a buffer.
    Moved(PathBuf),
}

/// A bookmark's name and text, kept on its line by [`LineMarks`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Note {
    /// The store's, distinct among its notes.
    id: u64,
    name: Option<String>,
    text: String,
}

/// The text of `row` of `text`, trimmed.
fn row_text(text: &Text, row: u32) -> String {
    let start = text.row_start(row);
    let end = start + text.row_len(row) as usize;
    text.slice_to_string(start..end).trim().to_owned()
}

/// A project's bookmarks: see the [module](self).
pub struct BookmarkStore {
    /// Every file's bookmarks, on their lines, and the root, canonical.
    marks: LineMarks<Note>,
    /// The state file, if there's a state directory.
    file: Option<PathBuf>,
    /// The state file's other keys, as read.
    other: Map<String, Value>,
    /// The number of the last write started, and of the last written: a
    /// write older than the last written is dropped, so they land in order.
    started: u64,
    written: Arc<Mutex<u64>>,
    /// The id of the last note made.
    notes: u64,
    /// The last write, until done: a newer one replaces it.
    writing: Option<Task<()>>,
    _quit: Subscription,
}

impl EventEmitter<BookmarkEvent> for BookmarkStore {}

impl LineMarkHost for BookmarkStore {
    type Payload = Note;

    fn line_marks(&mut self) -> &mut LineMarks<Note> {
        &mut self.marks
    }

    fn marks_moved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        cx.emit(BookmarkEvent::Moved(path));
        cx.notify();
    }

    fn marks_saved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.take_texts(&path);
        self.write(cx);
        cx.emit(BookmarkEvent::Changed(path));
        cx.notify();
    }

    fn disk_taken(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.take_texts(&path) {
            self.write(cx);
            cx.emit(BookmarkEvent::Changed(path));
            cx.notify();
        }
    }
}

impl BookmarkStore {
    /// The store of the project at `root`, shared by every window on it,
    /// reading its state file the first time.
    pub fn for_root(root: &Path, cx: &mut App) -> Entity<BookmarkStore> {
        let root = crate::disk_sync::canonicalize(root);
        if let Some(store) = (cx.try_global::<Stores>()).and_then(|stores| stores.0.get(&root)) {
            return store.clone();
        }
        let store = cx.new(|cx| BookmarkStore::load(root.clone(), cx));
        cx.default_global::<Stores>().0.insert(root, store.clone());
        store
    }

    fn load(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let file = state_dir(cx).map(|dir| state_file(&dir, &root));
        let quit = cx.on_app_quit(|store, _| {
            let writing = store.writing.take();
            async move {
                if let Some(writing) = writing {
                    writing.await;
                }
            }
        });
        let mut store = BookmarkStore {
            marks: LineMarks::new(root),
            file,
            other: Map::new(),
            started: 0,
            written: Arc::default(),
            notes: 0,
            writing: None,
            _quit: quit,
        };
        // One small file, read once per root before any editor opens a
        // file in it.
        if let Some(path) = store.file.clone() {
            let read = match fs::read(&path) {
                Ok(bytes) => store.read(&bytes),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.to_string()),
            };
            if let Err(error) = read {
                let file = path.display().to_string();
                let message = tr!("workbench-bookmarks-unreadable", file = file, error = error);
                Workbench::notify(cx, log::Level::Warn, message.to_string(), None);
            }
        }
        store
    }

    /// Takes in a state file's contents.
    fn read(&mut self, bytes: &[u8]) -> Result<(), String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let Value::Object(mut map) = value else {
            return Err(tr!("workbench-bookmarks-not-an-object").to_string());
        };
        let bookmarks = map.remove("bookmarks");
        self.other = map;
        let Some(Value::Array(bookmarks)) = bookmarks else {
            return Ok(());
        };
        for value in bookmarks {
            match serde_json::from_value::<Bookmark>(value) {
                Ok(bookmark) if bookmark.line > 0 => {
                    let note = self.note(bookmark.name, &bookmark.text);
                    self.marks
                        .add_on_disk(&bookmark.path, bookmark.line - 1, note);
                }
                Ok(_) => log::warn!("bookmarks: a bookmark on line 0, dropped"),
                Err(error) => log::warn!("bookmarks: an unreadable bookmark, dropped: {error}"),
            }
        }
        Ok(())
    }

    /// A new note of `name` and `text`, trimmed, with an id of its own.
    fn note(&mut self, name: Option<String>, text: &str) -> Note {
        self.notes += 1;
        Note {
            id: self.notes,
            name,
            text: text.trim().to_owned(),
        }
    }

    /// Takes the texts of the lines of the file at `path` on disk, as its
    /// buffers last saved or read it. Returns whether any changed.
    fn take_texts(&mut self, path: &Path) -> bool {
        let Some(text) = self.marks.disk_text(path).cloned() else {
            return false;
        };
        let mut changed = false;
        self.marks.update_on_disk(path, |row, note| {
            let now = row_text(&text, row);
            changed |= note.text != now;
            note.text = now;
        });
        changed
    }

    /// The project's root, canonical.
    pub fn root(&self) -> &Path {
        self.marks.root()
    }

    /// Whether `path` (absolute) is a file of the project, which can be
    /// bookmarked.
    pub fn holds(&self, path: &Path) -> bool {
        crate::disk_sync::canonicalize(path).starts_with(self.marks.root())
    }

    /// `row` (from 0) of the file at `path` (a key) as a bookmark.
    fn bookmark(&self, path: &Path, row: u32, note: &Note, missing: bool) -> Bookmark {
        let root = self.marks.root();
        Bookmark {
            path: path.strip_prefix(root).unwrap_or(path).to_owned(),
            line: row + 1,
            name: note.name.clone(),
            text: note.text.clone(),
            missing,
            id: note.id,
        }
    }

    /// Every bookmark, by file and line on disk, those of files gone from
    /// the disk marked missing.
    pub fn all(&self) -> Vec<Bookmark> {
        let mut all = Vec::new();
        for path in self.marks.files() {
            let missing = !path.exists();
            for (row, mark) in self.marks.on_disk(&path) {
                all.push(self.bookmark(&path, row, &mark.payload, missing));
            }
        }
        all
    }

    /// Every bookmark, by file and by line as the file's first open buffer
    /// has it (on disk if it isn't open), as a list of them shows them.
    /// None is marked missing: it's read as typing moves the lines, so it
    /// leaves the disk alone, for the caller to look at when it needs to.
    pub fn listed(&self) -> Vec<Bookmark> {
        let mut all = Vec::new();
        for path in self.marks.files() {
            for (row, mark) in self.marks.shown(&path, None) {
                all.push(self.bookmark(&path, row, &mark.payload, false));
            }
        }
        all
    }

    /// The row (from 0) of bookmark `id` of the file at `path`, as
    /// [`BookmarkStore::listed`] has it, if it's still there.
    fn row_of(&self, path: &Path, id: u64) -> Option<u32> {
        (self.marks.shown(path, None).into_iter())
            .find(|(_, mark)| mark.payload.id == id)
            .map(|(row, _)| row)
    }

    /// Names bookmark `id` ([`Bookmark::id`]) of the file at `path` `name`,
    /// or unnames it for `None`, wherever its line has moved. Returns
    /// whether it's still there.
    pub fn rename(
        &mut self,
        path: &Path,
        id: u64,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = self.marks.key(path);
        let Some(row) = self.row_of(&path, id) else {
            return false;
        };
        let changed = self.marks.change_on(&path, None, row, |note| {
            let changed = note.name != name;
            note.name = name.clone();
            changed
        });
        if changed {
            self.changed(path, cx);
        }
        true
    }

    /// Removes bookmark `id` ([`Bookmark::id`]) of the file at `path`,
    /// wherever its line has moved. Returns whether it was still there.
    pub fn remove(&mut self, path: &Path, id: u64, cx: &mut Context<Self>) -> bool {
        let path = self.marks.key(path);
        let Some(row) = self.row_of(&path, id) else {
            return false;
        };
        if !self.marks.remove_on(&path, None, row) {
            return false;
        }
        self.changed(path, cx);
        true
    }

    /// The bookmarks of the file at `path` in its first open buffer, by
    /// line there, or on disk if it isn't open.
    pub fn bookmarks(&self, path: &Path) -> Vec<Bookmark> {
        self.shown(path, None)
    }

    /// The bookmarks of the file at `path` in the open buffer `buffer`, by
    /// line there, or on disk if that isn't open.
    pub fn bookmarks_in(&self, path: &Path, buffer: BufferId) -> Vec<Bookmark> {
        self.shown(path, Some(buffer))
    }

    fn shown(&self, path: &Path, buffer: Option<BufferId>) -> Vec<Bookmark> {
        let path = self.marks.key(path);
        (self.marks.shown(&path, buffer).into_iter())
            .map(|(row, mark)| self.bookmark(&path, row, &mark.payload, false))
            .collect()
    }

    /// The name of the bookmark on `row` (from 0) of the open buffer
    /// `buffer` of the file at `path`: `None` if there's none there,
    /// `Some(None)` if it has no name.
    pub fn name_on(&self, path: &Path, buffer: BufferId, row: u32) -> Option<Option<String>> {
        (self.marks.shown(path, Some(buffer)).into_iter())
            .find(|(at, _)| *at == row)
            .map(|(_, mark)| mark.payload.name.clone())
    }

    /// Adds an unnamed bookmark on `row` (from 0) of the open buffer
    /// `buffer` of the file at `path`, whose text is `text`, or removes the
    /// one there. Returns whether one was added.
    pub fn toggle_in(
        &mut self,
        path: &Path,
        buffer: BufferId,
        row: u32,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = self.marks.key(path);
        let note = self.note(None, text);
        let added = self.marks.toggle(&path, Some(buffer), row, || note);
        self.changed(path, cx);
        added
    }

    /// Names the bookmark on `row` (from 0) of the open buffer `buffer` of
    /// the file at `path` `name`, or unnames it for `None`, adding one
    /// there, whose text is `text`, if there's none.
    pub fn name_in(
        &mut self,
        path: &Path,
        buffer: BufferId,
        row: u32,
        name: Option<String>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let path = self.marks.key(path);
        if self.name_on(&path, buffer, row).is_some() {
            // Every one shown as this one, so they agree if they part.
            let changed = self.marks.change_on(&path, Some(buffer), row, |note| {
                let changed = note.name != name;
                note.name = name.clone();
                changed
            });
            if changed {
                self.changed(path, cx);
            }
            return;
        }
        let note = self.note(name, text);
        self.marks.toggle(&path, Some(buffer), row, || note);
        self.changed(path, cx);
    }

    /// Removes the bookmarks of the file at `path`. Returns whether it had
    /// any.
    pub fn clear_file(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let path = self.marks.key(path);
        if !self.marks.clear_file(&path) {
            return false;
        }
        self.changed(path, cx);
        true
    }

    /// Removes every bookmark.
    pub fn clear_all(&mut self, cx: &mut Context<Self>) {
        for path in self.marks.clear() {
            self.changed(path, cx);
        }
    }

    /// The set of the file at `path` changed through the store.
    fn changed(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.marks.forget_unused(&path);
        self.write(cx);
        cx.emit(BookmarkEvent::Changed(path));
        cx.notify();
    }

    /// Writes the state file as the bookmarks are now, off the UI thread,
    /// in place of any write not started yet.
    fn write(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.file.clone() else {
            return;
        };
        let bytes = self.contents();
        self.started += 1;
        let (number, written) = (self.started, self.written.clone());
        let write = cx.background_spawn(async move {
            let mut written = written.lock().unwrap_or_else(|e| e.into_inner());
            if *written > number {
                return Ok(());
            }
            let options = WriteOptions {
                create_dirs: true,
                ..WriteOptions::default()
            };
            write_atomic(&path, &bytes, options)?;
            *written = number;
            io::Result::Ok(())
        });
        self.writing = Some(cx.spawn(async move |_, cx| {
            if let Err(error) = write.await {
                let message = tr!("workbench-bookmarks-save-failed", error = error.to_string());
                cx.update(|cx| {
                    Workbench::notify(cx, log::Level::Error, message.to_string(), None);
                });
            }
        }));
    }

    /// The state file's contents: the lines on disk.
    fn contents(&self) -> Vec<u8> {
        let mut map = self.other.clone();
        let mut bookmarks = Vec::new();
        for bookmark in self.all() {
            match serde_json::to_value(&bookmark) {
                Ok(value) => bookmarks.push(value),
                // A path JSON can't hold: not UTF-8.
                Err(error) => {
                    log::warn!("bookmarks: {} not kept: {error}", bookmark.path.display());
                }
            }
        }
        map.insert("bookmarks".into(), Value::Array(bookmarks));
        let mut bytes = serde_json::to_vec_pretty(&Value::Object(map)).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }
}

/// A window's bookmarks in its file editors: hands them to its root's
/// store and shows each one's bookmarks in its gutter.
struct BookmarkGutter {
    root: Option<PathBuf>,
    store: Option<Entity<BookmarkStore>>,
    _store_events: Option<Subscription>,
    editors: HashMap<EntityId, Shown>,
}

/// An editor followed.
struct Shown {
    editor: WeakEntity<EditorView>,
    /// The file and buffer it was last shown for: a Save As, or a buffer
    /// swapped in, shows it again.
    seen: Option<(PathBuf, BufferId)>,
    /// The text version it was last shown at. The glyphs' own anchors
    /// follow plain edits, but an edit replacing rows sweeps them where the
    /// store's line diff keeps a bookmark on its text: each new version is
    /// shown again from the store, which took the edit in first.
    version: Option<Version>,
    _changes: Subscription,
}

/// Each window's, by its workbench.
#[derive(Default)]
struct Gutters(HashMap<EntityId, Entity<BookmarkGutter>>);

impl Global for Gutters {}

/// Follows each window's root and file editors.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workbench: &mut Workbench, window, cx| {
        if window.is_none() {
            return;
        }
        let gutter = cx.new(|_| BookmarkGutter {
            root: None,
            store: None,
            _store_events: None,
            editors: HashMap::new(),
        });
        cx.observe_self({
            let gutter = gutter.downgrade();
            move |workbench, cx| {
                if let Some(gutter) = gutter.upgrade() {
                    follow(workbench, &gutter, cx);
                }
            }
        })
        .detach();
        follow(workbench, &gutter, cx);
        let id = cx.entity_id();
        cx.default_global::<Gutters>().0.insert(id, gutter);
        cx.on_release(move |_, cx| {
            if cx.has_global::<Gutters>() {
                cx.global_mut::<Gutters>().0.remove(&id);
            }
        })
        .detach();
    })
    .detach();
}

/// The window's root and file editors as `workbench` has them now. A
/// remote window's files aren't bookmarked.
fn follow(workbench: &Workbench, gutter: &Entity<BookmarkGutter>, cx: &mut Context<Workbench>) {
    let root = (workbench.root().map(Path::to_owned)).filter(|_| !workbench.is_remote(cx));
    let editors = match root {
        Some(_) => workbench.file_editors(cx),
        None => Vec::new(),
    };
    let moved = gutter.read(cx).root != root;
    let store = match (&root, moved) {
        (Some(root), true) => Some(BookmarkStore::for_root(root, cx)),
        _ => None,
    };
    gutter.update(cx, |gutter, cx| {
        if moved {
            gutter.let_go(&[], cx);
            gutter.root = root;
            gutter._store_events = (store.as_ref()).map(|store| {
                cx.subscribe(
                    store,
                    |this: &mut BookmarkGutter, _, _: &BookmarkEvent, cx| {
                        this.refresh(cx);
                    },
                )
            });
            gutter.store = store;
        }
        gutter.follow_editors(editors, cx);
    });
}

impl BookmarkGutter {
    /// Lets go of every editor not in `editors`: out of the store, its
    /// glyphs gone.
    fn let_go(&mut self, editors: &[Entity<EditorView>], cx: &mut Context<Self>) {
        let gone: Vec<EntityId> = (self.editors.keys())
            .filter(|id| !editors.iter().any(|editor| editor.entity_id() == **id))
            .copied()
            .collect();
        for id in gone {
            let Some(editor) = (self.editors.remove(&id)).and_then(|shown| shown.editor.upgrade())
            else {
                continue;
            };
            if let Some(store) = &self.store {
                store.update(cx, |store, cx| store.detach_editor(&editor, cx));
            }
            editor.update(cx, |view, cx| {
                let version = view.model().snapshot().version();
                view.set_lane_glyphs(version, Vec::new(), None, cx);
            });
        }
    }

    /// Takes in editors new to it and lets go of those gone.
    fn follow_editors(&mut self, editors: Vec<Entity<EditorView>>, cx: &mut Context<Self>) {
        self.let_go(&editors, cx);
        let Some(store) = self.store.clone() else {
            return;
        };
        for editor in editors {
            let id = editor.entity_id();
            if self.editors.contains_key(&id) {
                continue;
            }
            // Placed in the store first, so the glyphs are its rows.
            store.update(cx, |store, cx| store.attach_editor(&editor, cx));
            let changes = cx.observe(&editor, |this: &mut BookmarkGutter, editor, cx| {
                let id = editor.entity_id();
                let now = identity(&editor, cx);
                let version = Some(editor.read(cx).model().snapshot().version());
                if (this.editors.get(&id))
                    .is_some_and(|shown| shown.seen != now || shown.version != version)
                {
                    this.show(id, cx);
                }
            });
            let shown = Shown {
                editor: editor.downgrade(),
                seen: None,
                version: None,
                _changes: changes,
            };
            self.editors.insert(id, shown);
            self.show(id, cx);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<EntityId> = self.editors.keys().copied().collect();
        for id in ids {
            self.show(id, cx);
        }
    }

    /// Shows editor `id`'s bookmarks in its gutter, as the store has them
    /// in its buffer.
    fn show(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let Some(shown) = self.editors.get_mut(&id) else {
            return;
        };
        let Some(editor) = shown.editor.upgrade() else {
            return;
        };
        shown.seen = identity(&editor, cx);
        shown.version = Some(editor.read(cx).model().snapshot().version());
        let glyphs: Vec<LaneGlyph> = match (&shown.seen, &self.store) {
            (Some((path, buffer)), Some(store)) => (store.read(cx).bookmarks_in(path, *buffer))
                .into_iter()
                .map(|bookmark| LaneGlyph {
                    row: bookmark.line - 1,
                    kind: LaneGlyphKind::Bookmark,
                    label: bookmark.label(),
                })
                .collect(),
            _ => Vec::new(),
        };
        editor.update(cx, |view, cx| {
            if view.lane_glyphs() == glyphs {
                return;
            }
            let version = view.model().snapshot().version();
            view.set_lane_glyphs(version, glyphs, None, cx);
        });
    }
}

/// `editor`'s file and buffer, if it has a file.
fn identity(editor: &Entity<EditorView>, cx: &App) -> Option<(PathBuf, BufferId)> {
    let model = editor.read(cx).model();
    Some((model.path()?.to_owned(), model.buffer().id()))
}

/// Where a bookmark command acts: the active editor's file in the root's
/// store, and its carets' rows, the primary caret's first.
struct Target {
    store: Entity<BookmarkStore>,
    path: PathBuf,
    buffer: BufferId,
    /// Each with its text.
    rows: Vec<(u32, String)>,
}

impl Workbench {
    /// The bookmark store of the workbench's root, if it has one and isn't
    /// remote.
    pub fn bookmark_store(&self, cx: &mut App) -> Option<Entity<BookmarkStore>> {
        if self.is_remote(cx) {
            return None;
        }
        let root = self.root()?.to_owned();
        Some(BookmarkStore::for_root(&root, cx))
    }

    /// Says, in this window, that only files in the project folder can be
    /// bookmarked.
    pub(crate) fn say_outside(&self, cx: &mut Context<Self>) {
        let notice = Toast::info(tr!("workbench-bookmarks-outside"));
        self.toasts.update(cx, |layer, cx| layer.push(notice, cx));
    }

    /// Where a bookmark command acts, or, saying only files in the project
    /// folder can be bookmarked, `None`.
    fn bookmark_target(&self, cx: &mut Context<Self>) -> Option<Target> {
        let target = self.bookmark_store(cx).and_then(|store| {
            let model = self.active_editor(cx)?.read(cx).model();
            let path = model.path()?.to_owned();
            if !store.read(cx).holds(&path) {
                return None;
            }
            let text = model.text();
            let row = |offset: usize| text.offset_to_point(offset).row;
            let mut rows = vec![row(model.primary_selection().head())];
            for selection in model.selections() {
                let row = row(selection.head());
                if !rows.contains(&row) {
                    rows.push(row);
                }
            }
            Some(Target {
                path,
                buffer: model.buffer().id(),
                rows: rows
                    .into_iter()
                    .map(|row| (row, row_text(text, row)))
                    .collect(),
                store,
            })
        });
        if target.is_none() {
            self.say_outside(cx);
        }
        target
    }

    /// `bookmarks.toggle`: an unnamed bookmark on each caret's row, or the
    /// one there removed.
    pub(crate) fn toggle_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.bookmark_target(cx) else {
            return;
        };
        target.store.update(cx, |store, cx| {
            for (row, text) in &target.rows {
                store.toggle_in(&target.path, target.buffer, *row, text, cx);
            }
        });
    }

    /// `bookmarks.add_named`: asks for a name for the bookmark on the
    /// primary caret's row, which is added if there's none.
    pub(crate) fn add_named_bookmark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.bookmark_target(cx) else {
            return;
        };
        let Some((row, text)) = target.rows.into_iter().next() else {
            return;
        };
        let Some(editor) = self.active_editor(cx).cloned() else {
            return;
        };
        let version = editor.read(cx).model().snapshot().version();
        let name = (target
            .store
            .read(cx)
            .name_on(&target.path, target.buffer, row))
        .flatten()
        .unwrap_or_default();
        let modals = self.shell().read(cx).modals().clone();
        modals.update(cx, |layer, cx| layer.dismiss_modal(window, cx));
        let delegate = NamePrompt {
            store: target.store.downgrade(),
            path: target.path.clone(),
            buffer: target.buffer,
            row,
            text,
            name: name.clone(),
            previous_focus: window.focused(cx),
            _stale: None,
        };
        let placeholder = text!("workbench-bookmarks-name-placeholder");
        let picker = cx.new(|cx| Picker::new(delegate, placeholder, fe_ui::ui_theme(cx), cx));
        picker.update(cx, |picker, cx| {
            picker.show(window, cx);
            let input = picker.input().clone();
            input.update(cx, |input, cx| input.set_text(name.clone(), cx));
            // `show` took the empty query.
            picker.delegate.name = name;
        });
        // Its row is the buffer's at this version: the buffer changing
        // under it (a reload, another view's edit) or the editor going
        // closes it, so it never names another row.
        let weak = picker.downgrade();
        let (path, buffer) = (target.path.clone(), target.buffer);
        let stale = cx.observe_in(&editor, window, move |_, editor, window, cx| {
            let model = editor.read(cx).model();
            let same = model.path() == Some(path.as_path())
                && model.buffer().id() == buffer
                && model.snapshot().version() == version;
            if !same {
                (weak.update(cx, |picker, cx| picker.dismiss(window, cx))).ok();
            }
        });
        let gone = cx.observe_release_in(&editor, window, {
            let weak = picker.downgrade();
            move |_, _, window, cx| {
                (weak.update(cx, |picker, cx| picker.dismiss(window, cx))).ok();
            }
        });
        picker.update(cx, |picker, _| picker.delegate._stale = Some([stale, gone]));
        (self.shell().clone()).update(cx, |shell, cx| {
            shell.show_modal(NAME_PROMPT, picker, window, cx);
        });
    }

    /// The project's bookmarks as a list of them shows them, sorted by path,
    /// then line: those of the active editor's file as its buffer has them,
    /// the rest as [`BookmarkStore::listed`] has them. Also the active
    /// editor's file, if it's the project's, and its primary caret's row.
    pub(crate) fn bookmarks_from_caret(
        &self,
        store: &Entity<BookmarkStore>,
        cx: &App,
    ) -> (Vec<Bookmark>, Option<(PathBuf, u32)>) {
        let store = store.read(cx);
        let active = self.active_editor(cx).and_then(|editor| {
            let model = editor.read(cx).model();
            let path = model.path().filter(|path| store.holds(path))?;
            let text = model.text();
            let row = text.offset_to_point(model.primary_selection().head()).row;
            Some((path.to_owned(), model.buffer().id(), row))
        });
        let mut all = store.listed();
        let mut here = None;
        if let Some((path, buffer, row)) = active {
            let in_buffer = store.bookmarks_in(&path, buffer);
            let rel = (in_buffer.first())
                .map(|bookmark| bookmark.path.clone())
                .unwrap_or_else(|| {
                    let canonical = crate::disk_sync::canonicalize(&path);
                    let rel = canonical.strip_prefix(store.root()).map(Path::to_owned);
                    rel.unwrap_or(canonical)
                });
            all.retain(|bookmark| bookmark.path != rel);
            all.extend(in_buffer);
            here = Some((rel, row + 1));
        }
        all.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        (all, here)
    }

    /// `bookmarks.next` and `bookmarks.previous`: the caret to the next
    /// bookmark after the caret's line, or the previous one before it, in
    /// path then line order, wrapping past the last or first. A file that
    /// isn't open opens; one gone from the disk is passed over. A jump that
    /// back returns from.
    pub(crate) fn go_to_next_bookmark(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.bookmark_store(cx).and_then(|store| {
            let (all, here) = self.bookmarks_from_caret(&store, cx);
            let root = store.read(cx).root().to_owned();
            let at = |bookmark: &Bookmark| (bookmark.path.clone(), bookmark.line);
            // The first one past the caret, either way, then the rest in
            // turn, wrapping.
            let count = all.len();
            let start = match (&here, forward) {
                (None, true) => 0,
                (None, false) => count.checked_sub(1)?,
                (Some(here), true) => (all.iter())
                    .position(|bookmark| at(bookmark) > *here)
                    .unwrap_or(0),
                (Some(here), false) => (all.iter())
                    .rposition(|bookmark| at(bookmark) < *here)
                    .unwrap_or(count.checked_sub(1)?),
            };
            let mut gone: HashMap<&Path, bool> = HashMap::new();
            (0..count)
                .map(|step| match forward {
                    true => (start + step) % count,
                    false => (start + count - step) % count,
                })
                .map(|ix| &all[ix])
                .find(|bookmark| {
                    let path = bookmark.path.as_path();
                    !*(gone.entry(path)).or_insert_with(|| !root.join(path).exists())
                })
                .map(|bookmark| (root.join(&bookmark.path), bookmark.line))
        });
        let Some((path, line)) = found else {
            let notice = Toast::info(tr!("workbench-bookmarks-none-to-go-to"));
            self.toasts.update(cx, |layer, cx| layer.push(notice, cx));
            return;
        };
        self.open_document_at(path, Some(line), None, window, cx)
            .detach();
    }

    /// `bookmarks.clear_file`: the active file's bookmarks.
    pub(crate) fn clear_file_bookmarks(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.bookmark_target(cx) else {
            return;
        };
        (target.store).update(cx, |store, cx| store.clear_file(&target.path, cx));
    }

    /// `bookmarks.clear_all`: every bookmark of the project, once the user
    /// says so.
    pub(crate) fn clear_all_bookmarks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Asked from a file that can't be bookmarked, it says so, as the
        // other commands do.
        let Some(Target { store, .. }) = self.bookmark_target(cx) else {
            return;
        };
        Self::ask_to_clear_bookmarks(store, window, cx);
    }

    /// Clears every bookmark of `store`, once the user says so; nothing if
    /// it has none. Clear All Bookmarks' question, from the command or the
    /// Bookmarks view's header.
    pub(crate) fn ask_to_clear_bookmarks(
        store: Entity<BookmarkStore>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let count = store.read(cx).all().len();
        if count == 0 {
            return;
        }
        let question = tr!("workbench-bookmarks-clear-all-question", count = count);
        // Cancel is the default, as Move to Trash's question has it.
        let buttons = [
            PromptButton::Ok(tr!("workbench-bookmarks-cancel")),
            PromptButton::Other(tr!("workbench-bookmarks-clear-all-button")),
        ];
        let answer = window.prompt(PromptLevel::Warning, &question, None, &buttons, cx);
        cx.spawn(async move |cx| {
            if answer.await == Ok(1) {
                store.update(cx, |store, cx| store.clear_all(cx));
            }
        })
        .detach();
    }
}

/// Add Named Bookmark…'s prompt: the name as typed, and one row that names
/// the bookmark so, or unnamed when it's empty.
struct NamePrompt {
    store: WeakEntity<BookmarkStore>,
    path: PathBuf,
    buffer: BufferId,
    row: u32,
    /// The row's text, for a bookmark added.
    text: String,
    /// The query, trimmed.
    name: String,
    previous_focus: Option<FocusHandle>,
    /// Close it when its editor changes or goes.
    _stale: Option<[Subscription; 2]>,
}

impl NamePrompt {
    fn label(&self) -> SharedString {
        match self.name.is_empty() {
            true => tr!("workbench-bookmarks-name-none"),
            false => tr!("workbench-bookmarks-name-as", name = self.name.as_str()),
        }
    }

    fn restore_focus(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
    }
}

impl PickerDelegate for NamePrompt {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.name = query.trim().to_owned();
        cx.notify();
        let picker = cx.entity();
        // `Picker::matches_updated` borrows the picker, which is being
        // updated now.
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    fn match_count(&self) -> usize {
        1
    }

    fn match_id(&self, _: usize) -> SharedString {
        "bookmark-name".into()
    }

    fn render_match(&self, _: usize, _: bool, _: &App) -> AnyElement {
        div().truncate().child(self.label()).into_any_element()
    }

    fn match_label(&self, _: usize, _: &App) -> SharedString {
        self.label()
    }

    fn confirm(&mut self, _: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        self.restore_focus(window, cx);
        if let Some(store) = self.store.upgrade() {
            let name = Some(self.name.clone()).filter(|name| !name.is_empty());
            store.update(cx, |store, cx| {
                store.name_in(&self.path, self.buffer, self.row, name, &self.text, cx);
            });
        }
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.restore_focus(window, cx);
    }

    fn rows_fill_width(&self) -> bool {
        true
    }
}
