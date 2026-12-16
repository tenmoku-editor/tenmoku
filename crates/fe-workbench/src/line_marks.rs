//! Line marks: things the user set on lines of files (breakpoints and
//! bookmarks), kept on their code as the user edits, whatever each one
//! holds (its payload). A store keeps a [`LineMarks`] and hands it its
//! file editors ([`LineMarkHost::attach_editor`]); it keeps its own
//! sharing, persistence and events.
//!
//! - **Two places.** Each mark has its line in the file on disk, which is
//!   what a store persists, and, in each open buffer of the file, a row
//!   there. Unsaved edits move only the buffer's row; a save makes the rows
//!   of the text saved the lines on disk. So the lines on disk never hold
//!   unsaved rows, and closing without saving leaves them as they were.
//!   Two buffers of one file (two windows that opened it apart) each keep
//!   their own rows.
//! - **Anchored.** In a buffer, each mark holds an [`Anchor`] with
//!   [`Bias::Right`] at its row's start, and its row is read back from the
//!   anchor after each edit. A newline typed at the very start of the row
//!   (`O` on it, Enter at column 0) pushes the code down and the mark with
//!   it; deleting the newline before the row (joining it to the row above)
//!   collapses the anchor onto the row above, and deleting the row moves
//!   it to the row that survives in its place. Two that land on one row
//!   show as one, the first, the one that was higher up; a save of that
//!   text merges them, the first's payload kept.
//! - **Known limit: an empty row.** On an empty row, `O` on it and `o` on
//!   the row above are one edit, an insertion at one offset, so no anchor
//!   tells them apart: a mark on an empty row moves down with either.
//! - **Replaced rows.** An edit that replaces rows with rows (a reload
//!   from disk, its undo or redo, a formatter's rewrite) would sweep the
//!   anchors inside it to one end. So such an edit moves the rows by a line
//!   diff of the text before and after instead, as `git_blame` maps rows: a
//!   row the edit kept stays on its text, and one it replaced keeps its
//!   place in the replacement.
//! - **Saves.** A buffer's save (or reload) of a version is the file on
//!   disk, for every buffer of it: the rows that version had, as recorded
//!   when the marks saw it, are the lines on disk then, even if edits after
//!   it deleted or joined them. A buffer first seen with unsaved text (a
//!   restored backup) reads the file on disk to place the lines in its
//!   text.
//!
//! Untitled editors join once saved; an editor saved under a new path
//! leaves the old path's marks where they are and takes the new path's.

pub(crate) mod store;

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs, io,
    path::{Path, PathBuf},
};

use fe_buffer::{
    Anchor, Bias, BufferEvent, BufferId, BufferSnapshot, Edit, Subscription as BufferEvents, Text,
    Version,
};
use fe_gpui::EditorView;
use gpui::{Context, Entity, EntityId, Subscription};
use imara_diff::{Algorithm, Diff, InternedInput};

/// The most texts a buffer keeps since its last save, for a save that
/// lands after more edits; past it, the file on disk is read instead.
const KEPT_TEXTS: usize = 1024;

/// The text of the file at `path` on disk, decoded as a buffer reads it,
/// if it can be read.
fn read_disk(path: &Path) -> Option<Text> {
    let file = fs::File::open(path).ok()?;
    match Text::from_reader_detecting(io::BufReader::new(file)) {
        Ok(decoded) => Some(decoded.text),
        Err(error) => {
            log::warn!("line marks: can't read {}: {error}", path.display());
            None
        }
    }
}

/// A mark: its line on disk and its payload.
#[derive(Clone, Debug)]
pub(crate) struct Mark<T> {
    /// Unique in its [`LineMarks`], and in order of adding.
    id: u64,
    /// Its row (from 0) in the file on disk, as last saved, read or
    /// reloaded.
    pub(crate) disk: u32,
    pub(crate) payload: T,
}

/// What the marks saw of a buffer.
struct Seen {
    buffer: BufferId,
    dirty: bool,
    snapshot: BufferSnapshot,
}

impl Seen {
    fn of(editor: &EditorView) -> Seen {
        let buffer = editor.model().buffer();
        Seen {
            buffer: buffer.id(),
            dirty: buffer.is_dirty(),
            snapshot: buffer.snapshot(),
        }
    }
}

/// A mark's place in a buffer.
#[derive(Clone, Debug)]
struct Placed {
    id: u64,
    row: u32,
    /// At the row's start, right-biased.
    anchor: Anchor,
}

/// What a buffer held at a version.
struct Kept {
    version: Version,
    text: Text,
    /// The marks' rows then, as (id, row) by row, if the marks saw that
    /// version.
    rows: Option<Vec<(u64, u32)>>,
}

/// An open buffer of a file, and the file's marks in it.
struct Open {
    buffer: BufferId,
    events: BufferEvents,
    /// The buffer as of the rows.
    snapshot: BufferSnapshot,
    dirty: bool,
    /// The file on disk, if known: as the buffer last read or saved it,
    /// or as another buffer of the file saved it since.
    disk: Option<Text>,
    /// Whether `disk` is the buffer's own, so that its being clean means
    /// it holds `disk`.
    own_disk: bool,
    /// The buffer's versions since its last save, oldest first.
    kept: VecDeque<Kept>,
    /// Every one of the file's marks, by row. On a row, the first is the
    /// one shown.
    placed: Vec<Placed>,
}

impl Open {
    /// Places `marks` in `seen`'s buffer, whose file on disk holds `disk`.
    fn new<T>(seen: Seen, events: BufferEvents, disk: Option<Text>, marks: &[Mark<T>]) -> Self {
        let mut open = Open {
            buffer: seen.buffer,
            events,
            kept: VecDeque::new(),
            snapshot: seen.snapshot,
            dirty: seen.dirty,
            disk,
            own_disk: true,
            placed: Vec::new(),
        };
        let rows: Vec<u32> = marks.iter().map(|mark| mark.disk).collect();
        let rows = open.rows_of_disk(&rows);
        open.placed = (marks.iter().zip(rows))
            .map(|(mark, row)| Placed {
                id: mark.id,
                row,
                anchor: row_anchor(&open.snapshot, row),
            })
            .collect();
        open.placed.sort_by_key(|placed| placed.row);
        open.note_rows();
        open
    }

    fn rows(&self) -> Vec<(u64, u32)> {
        (self.placed.iter())
            .map(|placed| (placed.id, placed.row))
            .collect()
    }

    fn keep(&mut self, kept: Kept) {
        self.kept.push_back(kept);
        if self.kept.len() > KEPT_TEXTS {
            self.kept.pop_front();
        }
    }

    /// Records the rows as of the version seen.
    fn note_rows(&mut self) {
        let version = self.snapshot.version();
        let rows = self.rows();
        match self.kept.back_mut() {
            Some(kept) if kept.version == version => kept.rows = Some(rows),
            _ => self.keep(Kept {
                version,
                text: self.snapshot.text().clone(),
                rows: Some(rows),
            }),
        }
    }

    fn last_row(&self) -> u32 {
        self.snapshot.text().row_count() - 1
    }

    /// The file on disk's text, unless the buffer's is known to be it.
    fn differing_disk(&self) -> Option<&Text> {
        self.disk.as_ref().filter(|_| self.dirty || !self.own_disk)
    }

    /// Where `rows` of the buffer are in the file on disk.
    fn disk_of_rows(&self, rows: &[u32]) -> Vec<u32> {
        match self.differing_disk() {
            Some(disk) => map_rows(self.snapshot.text(), disk, rows),
            None => rows.to_vec(),
        }
    }

    /// Where `rows` of the file on disk are in the buffer.
    fn rows_of_disk(&self, rows: &[u32]) -> Vec<u32> {
        let last = self.last_row();
        match self.differing_disk() {
            Some(disk) => map_rows(disk, self.snapshot.text(), rows),
            None => rows.iter().map(|row| (*row).min(last)).collect(),
        }
    }

    /// Places a mark on `row`, after any already there.
    fn place(&mut self, id: u64, row: u32) {
        let at = self.placed.partition_point(|placed| placed.row <= row);
        let anchor = row_anchor(&self.snapshot, row);
        self.placed.insert(at, Placed { id, row, anchor });
    }

    /// The ids on `row`.
    fn ids_on(&self, row: u32) -> Vec<u64> {
        (self.placed.iter())
            .filter(|placed| placed.row == row)
            .map(|placed| placed.id)
            .collect()
    }

    /// The rows read back after the edits to `seen`, by line diff if
    /// `replaced`, else from the anchors.
    fn follow(&mut self, seen: &Seen, replaced: bool) {
        let snapshot = &seen.snapshot;
        let text = snapshot.text();
        if replaced {
            let rows: Vec<u32> = self.placed.iter().map(|placed| placed.row).collect();
            let rows = map_rows(self.snapshot.text(), text, &rows);
            for (placed, row) in self.placed.iter_mut().zip(rows) {
                placed.row = row;
                placed.anchor = row_anchor(snapshot, row);
            }
        } else {
            let floor = snapshot.oldest_version();
            let last = text.row_count() - 1;
            for placed in &mut self.placed {
                if placed.anchor.version() >= floor {
                    placed.row = text.offset_to_point(snapshot.resolve(&placed.anchor)).row;
                    placed.anchor = snapshot.refresh(&placed.anchor);
                } else {
                    // Compacted away below it: by its number.
                    placed.row = placed.row.min(last);
                    placed.anchor = row_anchor(snapshot, placed.row);
                }
            }
        }
        // Stable: of two now on one row, the one higher up stays first.
        self.placed.sort_by_key(|placed| placed.row);
    }

    /// The rows at `version`, whose text is `text`: as seen then, or
    /// carried there by line diff from the last version seen before it.
    /// Only those of marks placed by then.
    fn rows_at(&self, version: Version, text: &Text) -> Vec<(u64, u32)> {
        let seen = (self.kept.iter().rev())
            .filter(|kept| kept.version <= version)
            .find_map(|kept| Some((kept, kept.rows.as_ref()?)));
        let Some((kept, rows)) = seen else {
            return Vec::new();
        };
        if kept.version == version {
            return rows.clone();
        }
        let numbers: Vec<u32> = rows.iter().map(|(_, row)| *row).collect();
        let carried = map_rows(&kept.text, text, &numbers);
        let mut rows: Vec<(u64, u32)> = (rows.iter().map(|(id, _)| *id)).zip(carried).collect();
        rows.sort_by_key(|(_, row)| *row);
        rows
    }
}

/// Whether `range` of `text` holds a newline.
fn spans_rows(text: &Text, range: &std::ops::Range<usize>) -> bool {
    range.end > range.start
        && text.offset_to_point(range.start).row != text.offset_to_point(range.end).row
}

/// Whether an edit of `edits`, from `before` to `after`, replaced rows
/// with rows.
fn replaces_rows(before: &Text, after: &Text, edits: &[Edit]) -> bool {
    (edits.iter()).any(|edit| spans_rows(before, &edit.old) && spans_rows(after, &edit.new))
}

/// A file's marks.
struct FileMarks<T> {
    /// By line on disk, then id. Two are on one line only while one of
    /// them is on text not saved yet.
    marks: Vec<Mark<T>>,
    /// Its open buffers. The first's rows are the file's.
    open: Vec<Open>,
}

impl<T> Default for FileMarks<T> {
    fn default() -> Self {
        FileMarks {
            marks: Vec::new(),
            open: Vec::new(),
        }
    }
}

impl<T: Clone + PartialEq> FileMarks<T> {
    fn mark_mut(&mut self, id: u64) -> Option<&mut Mark<T>> {
        self.marks.iter_mut().find(|mark| mark.id == id)
    }

    fn sort(&mut self) {
        self.marks.sort_by_key(|mark| (mark.disk, mark.id));
    }

    fn open_index(&self, buffer: Option<BufferId>) -> Option<usize> {
        match buffer {
            Some(buffer) => self.open.iter().position(|open| open.buffer == buffer),
            None => (!self.open.is_empty()).then_some(0),
        }
    }

    /// The marks shown, as (row, mark), by row: those in the open buffer
    /// `at`, or on disk. One per row, the first.
    fn shown(&self, at: Option<usize>) -> Vec<(u32, &Mark<T>)> {
        let mut shown: Vec<(u32, &Mark<T>)> = match at.and_then(|at| self.open.get(at)) {
            Some(open) => (open.placed.iter())
                .filter_map(|placed| {
                    let mark = self.marks.iter().find(|mark| mark.id == placed.id)?;
                    Some((placed.row, mark))
                })
                .collect(),
            None => (self.marks.iter()).map(|mark| (mark.disk, mark)).collect(),
        };
        shown.dedup_by_key(|(row, _)| *row);
        shown
    }

    /// The rows shown in the first open buffer, or on disk, with each
    /// one's payload: what a change of tells that the marks moved.
    fn rows(&self) -> Vec<(u32, T)> {
        (self.shown(self.open_index(None)).into_iter())
            .map(|(row, mark)| (row, mark.payload.clone()))
            .collect()
    }

    /// The ids on `row`: in the open buffer `at`, or on disk.
    fn ids_on(&self, at: Option<usize>, row: u32) -> Vec<u64> {
        match at.and_then(|at| self.open.get(at)) {
            Some(open) => open.ids_on(row),
            None => (self.marks.iter())
                .filter(|mark| mark.disk == row)
                .map(|mark| mark.id)
                .collect(),
        }
    }

    fn remove_ids(&mut self, ids: &[u64]) {
        self.marks.retain(|mark| !ids.contains(&mark.id));
        for open in &mut self.open {
            open.placed.retain(|placed| !ids.contains(&placed.id));
        }
    }

    /// With no buffer open, keeps the first of any on one line.
    fn merge_on_disk(&mut self) {
        if self.open.is_empty() {
            self.marks.dedup_by_key(|mark| mark.disk);
        }
    }
}

/// A right-biased anchor at the start of `row` (clamped to the last).
fn row_anchor(snapshot: &BufferSnapshot, row: u32) -> Anchor {
    snapshot.anchor_at(snapshot.text().row_start(row), Bias::Right)
}

/// An editor handed to the marks.
struct Watched {
    /// Its path as its model gave it, and that resolved; `None` while
    /// untitled.
    path: Option<(PathBuf, PathBuf)>,
    buffer: BufferId,
    _subscriptions: [Subscription; 2],
}

/// What taking in a buffer's edits and saves did.
#[derive(Clone, Copy, Debug, Default)]
struct Synced {
    /// The marks moved in a buffer, or show as fewer.
    moved: bool,
    /// The lines on disk changed.
    saved: bool,
    /// A save or reload made the file on disk the buffer's text.
    taken: bool,
}

/// The marks of a project's files, each with a payload `T`: see the
/// [module](self).
pub(crate) struct LineMarks<T> {
    /// Canonical.
    root: PathBuf,
    /// By canonical path.
    files: BTreeMap<PathBuf, FileMarks<T>>,
    next_id: u64,
    editors: HashMap<EntityId, Watched>,
}

impl<T: Clone + PartialEq> LineMarks<T> {
    /// No marks yet, of the project at `root`, which is canonical.
    pub(crate) fn new(root: PathBuf) -> Self {
        LineMarks {
            root,
            files: BTreeMap::new(),
            next_id: 0,
            editors: HashMap::new(),
        }
    }

    /// The project's root, canonical.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The key for `path`: absolute (relative to the root if it isn't)
    /// and resolved.
    pub(crate) fn key(&self, path: &Path) -> PathBuf {
        if self.files.contains_key(path) {
            return path.to_owned();
        }
        crate::disk_sync::canonicalize(&self.root.join(path))
    }

    /// The marks of the file at `path`, as (row from 0, mark) by row: in
    /// the open buffer `buffer`, or the first open buffer for `None`, or
    /// on disk if that isn't open. One per row, the first.
    pub(crate) fn shown(&self, path: &Path, buffer: Option<BufferId>) -> Vec<(u32, &Mark<T>)> {
        let Some(file) = self.files.get(&self.key(path)) else {
            return Vec::new();
        };
        file.shown(file.open_index(buffer))
    }

    /// The marks of the file at `path` by their lines on disk (rows from
    /// 0), as last saved, whatever buffers of it hold unsaved.
    pub(crate) fn on_disk(&self, path: &Path) -> Vec<(u32, &Mark<T>)> {
        let Some(file) = self.files.get(&self.key(path)) else {
            return Vec::new();
        };
        file.shown(None)
    }

    fn open_in(&self, path: &Path, buffer: BufferId) -> Option<&Open> {
        let file = self.files.get(&self.key(path))?;
        Some(&file.open[file.open_index(Some(buffer))?])
    }

    /// Where `rows` (from 0) of the file at `path` on disk are in the open
    /// buffer `buffer`, as marks are placed: by the buffer's text against
    /// the file's on disk. Not open there, the rows themselves.
    pub(crate) fn rows_of_disk(&self, path: &Path, buffer: BufferId, rows: &[u32]) -> Vec<u32> {
        match self.open_in(path, buffer) {
            Some(open) => open.rows_of_disk(rows),
            None => rows.to_vec(),
        }
    }

    /// Where `rows` (from 0) of the open buffer `buffer` of the file at
    /// `path` are in the file on disk, as rows from 0, as a mark added on
    /// them is placed. Not open there, the rows themselves.
    pub(crate) fn disk_of_rows(&self, path: &Path, buffer: BufferId, rows: &[u32]) -> Vec<u32> {
        match self.open_in(path, buffer) {
            Some(open) => {
                let last = open.last_row();
                let rows: Vec<u32> = rows.iter().map(|row| (*row).min(last)).collect();
                open.disk_of_rows(&rows)
            }
            None => rows.to_vec(),
        }
    }

    /// Every file the marks know, with marks or open, in order.
    pub(crate) fn paths(&self) -> impl Iterator<Item = &Path> {
        self.files.keys().map(PathBuf::as_path)
    }

    /// The files with marks, in order.
    pub(crate) fn files(&self) -> Vec<PathBuf> {
        (self.files.iter())
            .filter(|(_, file)| !file.marks.is_empty())
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Adds `payload` on line `row` (from 0) on disk of the file at
    /// `path`, as a store reads its marks, unless one is on that line
    /// already. Returns whether it was added.
    pub(crate) fn add_on_disk(&mut self, path: &Path, row: u32, payload: T) -> bool {
        let path = crate::disk_sync::canonicalize(&self.root.join(path));
        let file = self.files.entry(path).or_default();
        if !file.ids_on(None, row).is_empty() {
            return false;
        }
        self.next_id += 1;
        let id = self.next_id;
        add(file, id, None, row, payload);
        true
    }

    /// Adds a mark of `payload()` on `row` (from 0) of the file at `path`,
    /// or removes those there, in its open buffer `buffer` (the first for
    /// `None`) or on disk. Returns whether one was added. While the file
    /// is open, a row past its end is its last.
    pub(crate) fn toggle(
        &mut self,
        path: &Path,
        buffer: Option<BufferId>,
        row: u32,
        payload: impl FnOnce() -> T,
    ) -> bool {
        let path = self.key(path);
        let file = self.files.entry(path).or_default();
        let at = file.open_index(buffer);
        let row = match at {
            Some(at) => row.min(file.open[at].last_row()),
            None => row,
        };
        let there = file.ids_on(at, row);
        if !there.is_empty() {
            file.remove_ids(&there);
            return false;
        }
        self.next_id += 1;
        add(file, self.next_id, at, row, payload());
        true
    }

    /// Calls `change` on the payload of every mark on `row` (from 0) of
    /// the file at `path`, in its open buffer `buffer` (the first for
    /// `None`) or on disk: every one shown as one, so they agree if they
    /// part again. Returns whether any call said it changed one.
    pub(crate) fn change_on(
        &mut self,
        path: &Path,
        buffer: Option<BufferId>,
        row: u32,
        mut change: impl FnMut(&mut T) -> bool,
    ) -> bool {
        let path = self.key(path);
        let Some(file) = self.files.get_mut(&path) else {
            return false;
        };
        let at = file.open_index(buffer);
        let mut changed = false;
        for id in file.ids_on(at, row) {
            if let Some(mark) = file.mark_mut(id) {
                changed |= change(&mut mark.payload);
            }
        }
        changed
    }

    /// Removes the marks on `row` (from 0) of the file at `path`, in its
    /// open buffer `buffer` (the first for `None`) or on disk. Returns
    /// whether there were any.
    pub(crate) fn remove_on(&mut self, path: &Path, buffer: Option<BufferId>, row: u32) -> bool {
        let path = self.key(path);
        let Some(file) = self.files.get_mut(&path) else {
            return false;
        };
        let ids = file.ids_on(file.open_index(buffer), row);
        if ids.is_empty() {
            return false;
        }
        file.remove_ids(&ids);
        true
    }

    /// Removes every mark. Returns the files that had any.
    pub(crate) fn clear(&mut self) -> Vec<PathBuf> {
        let paths = self.files();
        for path in &paths {
            if let Some(file) = self.files.get_mut(path) {
                file.marks.clear();
                for open in &mut file.open {
                    open.placed.clear();
                }
            }
        }
        paths
    }

    /// Removes the marks of the file at `path`. Returns whether it had any.
    pub(crate) fn clear_file(&mut self, path: &Path) -> bool {
        let Some(file) = self.files.get_mut(&self.key(path)) else {
            return false;
        };
        let had = !file.marks.is_empty();
        file.marks.clear();
        for open in &mut file.open {
            open.placed.clear();
        }
        had
    }

    /// The text of the file at `path` on disk as its open buffers last
    /// read or saved it, if one is open and knows it.
    pub(crate) fn disk_text(&self, path: &Path) -> Option<&Text> {
        let file = self.files.get(&self.key(path))?;
        (file.open.iter()).find_map(|open| open.disk.as_ref())
    }

    /// Calls `change` on the payload of each mark of the file at `path`,
    /// with its line on disk (a row from 0).
    pub(crate) fn update_on_disk(&mut self, path: &Path, mut change: impl FnMut(u32, &mut T)) {
        let path = self.key(path);
        if let Some(file) = self.files.get_mut(&path) {
            for mark in &mut file.marks {
                change(mark.disk, &mut mark.payload);
            }
        }
    }

    /// Drops what's kept of the file at `path`, a key, if it has no marks
    /// and no buffer open.
    pub(crate) fn forget_unused(&mut self, path: &Path) {
        if (self.files.get(path)).is_some_and(|file| file.marks.is_empty() && file.open.is_empty())
        {
            self.files.remove(path);
        }
    }

    /// Places the marks of the file at `path` in `seen`'s buffer, unless
    /// they're placed there already.
    fn open(&mut self, path: PathBuf, seen: Seen, events: BufferEvents) -> Synced {
        let file = self.files.entry(path.clone()).or_default();
        if file.open.iter().any(|open| open.buffer == seen.buffer) {
            return self.sync(&path, seen, true);
        }
        let before = file.rows();
        // Text not on disk (a restored backup): the file's, to place the
        // lines on disk in it.
        let disk = match seen.dirty {
            true => read_disk(&path),
            false => Some(seen.snapshot.text().clone()),
        };
        let open = Open::new(seen, events, disk, &file.marks);
        file.open.push(open);
        Synced {
            moved: file.rows() != before,
            saved: false,
            taken: false,
        }
    }

    /// The last editor of `buffer` on `path` went: its rows go with it,
    /// the lines on disk staying as they are. Returns whether the marks
    /// shown moved.
    fn close(&mut self, path: &Path, buffer: BufferId) -> bool {
        let others = (self.editors.values()).any(|watched| {
            watched.buffer == buffer && watched.path.as_ref().is_some_and(|(_, at)| at == path)
        });
        let Some(file) = self.files.get_mut(path) else {
            return false;
        };
        let Some(at) = file.open.iter().position(|open| open.buffer == buffer) else {
            return false;
        };
        if others {
            return false;
        }
        let before = file.rows();
        file.open.remove(at);
        file.merge_on_disk();
        let moved = file.rows() != before;
        self.forget_unused(path);
        moved
    }

    /// Takes in the edits and saves of `seen`'s buffer of the file at
    /// `path` since last seen (its saves only if `saves`).
    fn sync(&mut self, path: &Path, seen: Seen, saves: bool) -> Synced {
        let Some(file) = self.files.get_mut(path) else {
            return Synced::default();
        };
        let Some(at) = file.open.iter().position(|open| open.buffer == seen.buffer) else {
            return Synced::default();
        };
        let events = file.open[at].events.drain();
        let open = &file.open[at];
        if events.is_empty()
            && open.snapshot.version() == seen.snapshot.version()
            && open.dirty == seen.dirty
        {
            return Synced::default();
        }
        let shown = file.rows();
        let open = &mut file.open[at];
        let mut replaced = false;
        let mut saved = None;
        let mut before = open.snapshot.text().clone();
        for event in events {
            match event {
                BufferEvent::Edited {
                    to, edits, text, ..
                } => {
                    replaced = replaced || replaces_rows(&before, &text, &edits);
                    open.keep(Kept {
                        version: to,
                        text: text.clone(),
                        rows: None,
                    });
                    before = text;
                }
                BufferEvent::Saved { version } if saves => saved = Some(version),
                BufferEvent::Saved { .. } => {}
            }
        }
        let rows_before = open.rows();
        if open.snapshot.version() != seen.snapshot.version() {
            open.follow(&seen, replaced);
        }
        open.snapshot = seen.snapshot;
        open.dirty = seen.dirty;
        open.note_rows();
        let rows_after = open.rows();
        let mut on_disk = false;
        if let Some(version) = saved {
            on_disk = self.save(path, at, version);
        }
        let Some(file) = self.files.get(path) else {
            return Synced::default();
        };
        Synced {
            moved: rows_after != rows_before || file.rows() != shown,
            saved: on_disk,
            taken: saved.is_some(),
        }
    }

    /// The open buffer `at` of the file at `path` saved (or reloaded)
    /// `version`: the rows of that version are the lines on disk, in this
    /// buffer and every other of the file. Returns whether any line on
    /// disk changed.
    fn save(&mut self, path: &Path, at: usize, version: Version) -> bool {
        let Some(file) = self.files.get_mut(path) else {
            return false;
        };
        let open = &mut file.open[at];
        let now = open.rows();
        let current = open.snapshot.version() == version;
        let (text, then) = match current {
            true => (open.snapshot.text().clone(), now.clone()),
            false => {
                let text = (open.kept.iter())
                    .find(|kept| kept.version == version)
                    .map(|kept| kept.text.clone())
                    .or_else(|| read_disk(path));
                match text {
                    Some(text) => {
                        let then = open.rows_at(version, &text);
                        (text, then)
                    }
                    // Not known: as the text now.
                    None => (open.snapshot.text().clone(), now.clone()),
                }
            }
        };
        // Only those still there: one removed since doesn't merge another.
        let then: Vec<(u64, u32)> = (then.into_iter())
            .filter(|(id, _)| now.iter().any(|(is, _)| is == id))
            .collect();
        // Set since that version: from where they are now.
        let later: Vec<(u64, u32)> = (now.iter())
            .filter(|(id, _)| !then.iter().any(|(was, _)| was == id))
            .copied()
            .collect();
        let numbers: Vec<u32> = later.iter().map(|(_, row)| *row).collect();
        let carried = match current {
            true => numbers,
            false => map_rows(open.snapshot.text(), &text, &numbers),
        };
        // On one row of the text saved: one now, the first shown then.
        let mut merged = Vec::new();
        for pair in then.windows(2) {
            if pair[0].1 == pair[1].1 {
                merged.push(pair[1].0);
            }
        }
        let lines: Vec<(u64, u32)> = (then.into_iter())
            .chain(later.iter().map(|(id, _)| *id).zip(carried))
            .collect();
        open.kept.retain(|kept| kept.version >= version);
        if current {
            open.dirty = false;
        }
        // The file on disk is this text now, for every buffer of it.
        for (ix, other) in file.open.iter_mut().enumerate() {
            other.disk = Some(text.clone());
            other.own_disk = ix == at;
        }
        let mut changed = !merged.is_empty();
        file.remove_ids(&merged);
        for (id, line) in lines {
            if let Some(mark) = file.mark_mut(id)
                && mark.disk != line
            {
                mark.disk = line;
                changed = true;
            }
        }
        file.sort();
        changed
    }
}

/// Adds the mark `id` of `payload` on `row` of `file`'s open buffer `at`,
/// or on disk for `None`, and places it in every open buffer.
fn add<T: Clone + PartialEq>(
    file: &mut FileMarks<T>,
    id: u64,
    at: Option<usize>,
    row: u32,
    payload: T,
) {
    let disk = match at {
        Some(at) => file.open[at].disk_of_rows(&[row])[0],
        None => row,
    };
    file.marks.push(Mark { id, disk, payload });
    file.sort();
    for (ix, open) in file.open.iter_mut().enumerate() {
        let placed = match Some(ix) == at {
            true => row,
            false => open.rows_of_disk(&[disk])[0],
        };
        open.place(id, placed);
        open.note_rows();
    }
}

/// Where `rows` of `old` are in `new`, by a line diff: a row in text both
/// keep follows it, one in text `new` replaced keeps its place in the
/// replacement (its last row, if the replacement is shorter), and one in
/// text `new` deleted goes to the row after, which took its place.
fn map_rows(old: &Text, new: &Text, rows: &[u32]) -> Vec<u32> {
    let (old_text, new_text) = (old.to_string(), new.to_string());
    let input = InternedInput::new(old_text.as_str(), new_text.as_str());
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let hunks: Vec<_> = diff.hunks().collect();
    let last = new.row_count() - 1;
    (rows.iter())
        .map(|&row| {
            let mut shift = 0i64;
            for hunk in &hunks {
                if row < hunk.before.start {
                    break;
                }
                if row < hunk.before.end {
                    let into = row - hunk.before.start;
                    let len = hunk.after.end - hunk.after.start;
                    return (hunk.after.start + into.min(len.saturating_sub(1))).min(last);
                }
                shift = i64::from(hunk.after.end) - i64::from(hunk.before.end);
            }
            (i64::from(row) + shift).clamp(0, i64::from(last)) as u32
        })
        .collect()
}

/// A store keeping [`LineMarks`]: handed editors, it keeps its marks on
/// their code, and hears when they move.
pub(crate) trait LineMarkHost: Sized + 'static {
    type Payload: Clone + PartialEq + 'static;

    fn line_marks(&mut self) -> &mut LineMarks<Self::Payload>;

    /// Edits moved the marks of the file at `path` (a key) in a buffer, or
    /// showed two as one, or a buffer of it closing showed them as on
    /// disk.
    fn marks_moved(&mut self, path: PathBuf, cx: &mut Context<Self>);

    /// A save or a reload of the file at `path` (a key) moved its lines
    /// on disk.
    fn marks_saved(&mut self, path: PathBuf, cx: &mut Context<Self>);

    /// A save or a reload of the file at `path` (a key) made the file on
    /// disk a buffer's text ([`LineMarks::disk_text`]) without moving its
    /// lines on disk, which [`LineMarkHost::marks_saved`] tells instead.
    fn disk_taken(&mut self, _path: PathBuf, _cx: &mut Context<Self>) {}

    /// Follows `editor`'s file from now on, placing its marks in its
    /// buffer if it's the first editor of that buffer.
    fn attach_editor(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        attach(self, editor, cx);
    }

    /// Stops following `editor`'s file.
    fn detach_editor(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let seen = editor.read_with(cx, |view, _| Seen::of(view));
        detach_seen(self, editor.entity_id(), Some(seen), true, cx);
    }
}

fn attach<H: LineMarkHost>(host: &mut H, editor: &Entity<EditorView>, cx: &mut Context<H>) {
    let id = editor.entity_id();
    if host.line_marks().editors.contains_key(&id) {
        return;
    }
    // Subscribed as seen, so its events follow from the version seen.
    let (raw, seen, events) = editor.update(cx, |view, _| {
        let events = view.model_mut().buffer_mut().subscribe();
        (
            view.model().path().map(Path::to_owned),
            Seen::of(view),
            events,
        )
    });
    let subscriptions = [
        cx.observe(editor, |host, editor, cx| editor_changed(host, &editor, cx)),
        cx.observe_release(editor, move |host, view, cx| {
            detach_seen(host, id, Some(Seen::of(view)), true, cx)
        }),
    ];
    let marks = host.line_marks();
    let path = raw.map(|raw| {
        let path = marks.key(&raw);
        (raw, path)
    });
    marks.editors.insert(
        id,
        Watched {
            path: path.clone(),
            buffer: seen.buffer,
            _subscriptions: subscriptions,
        },
    );
    if let Some((_, path)) = path {
        let synced = marks.open(path.clone(), seen, events);
        tell(host, path, synced, cx);
    }
}

/// Tells `host` what taking in a buffer of the file at `path` did.
fn tell<H: LineMarkHost>(host: &mut H, path: PathBuf, synced: Synced, cx: &mut Context<H>) {
    if synced.moved {
        host.marks_moved(path.clone(), cx);
    }
    if synced.saved {
        host.marks_saved(path, cx);
    } else if synced.taken {
        host.disk_taken(path, cx);
    }
}

/// Stops following the editor `id`, taking in what `seen` saw of its
/// buffer first if it's the one it had (saves only if `saves`).
fn detach_seen<H: LineMarkHost>(
    host: &mut H,
    id: EntityId,
    seen: Option<Seen>,
    saves: bool,
    cx: &mut Context<H>,
) {
    let Some(watched) = host.line_marks().editors.remove(&id) else {
        return;
    };
    if let Some((_, path)) = watched.path {
        if let Some(seen) = seen.filter(|seen| seen.buffer == watched.buffer) {
            let synced = host.line_marks().sync(&path, seen, saves);
            tell(host, path.clone(), synced, cx);
        }
        if host.line_marks().close(&path, watched.buffer) {
            host.marks_moved(path, cx);
        }
    }
}

/// `editor` notified: it may have edited, saved or been saved under a new
/// path.
fn editor_changed<H: LineMarkHost>(host: &mut H, editor: &Entity<EditorView>, cx: &mut Context<H>) {
    let id = editor.entity_id();
    let Some(watched) = host.line_marks().editors.get(&id) else {
        return;
    };
    let (was, buffer) = (watched.path.clone(), watched.buffer);
    let (raw, seen) = editor.read_with(cx, |view, _| {
        (view.model().path().map(Path::to_owned), Seen::of(view))
    });
    let same_path = match (&was, &raw) {
        (Some((was, _)), Some(raw)) => was == raw,
        (None, None) => true,
        _ => false,
    };
    if same_path && buffer == seen.buffer {
        if let Some((_, path)) = was {
            let synced = host.line_marks().sync(&path, seen, true);
            tell(host, path, synced, cx);
        }
        return;
    }
    // Saved under a new path, or given another buffer: off the old file,
    // onto the new. A save under a new path isn't one of the old file,
    // whose lines on disk stay as they are.
    detach_seen(host, id, Some(seen), same_path, cx);
    attach(host, editor, cx);
}
