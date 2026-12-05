//! The [`BufferSet`] a [`fe_editor::Changeset`] reaches the workbench's
//! buffers through: each open editor's shared buffer by its [`BufferId`],
//! the buffers the lanes hold with no editor ([`LaneBuffers`]), and the
//! buffers made for the files a turn creates.
//!
//! An editor's buffer is lent as its [`BufferMut`] guard, whose drop catches
//! the editor's model up, so the guards of every distinct buffer are held at
//! once, nested one editor update per buffer ([`with_editors`]). Splits of
//! one buffer are lent once. A lane's buffer an editor shows is lent through
//! the editor, so it is never borrowed twice.
//!
//! [`BufferSet::load`] gives a file's one buffer: an editor's, a lane's,
//! else the file read into a buffer the lanes then hold, with no editor.
//! A new file's and a deletion's preconditions read the file through
//! [`BufferSet::file_now`], from that buffer if there is one, else from
//! disk (a buffer only read-only editors show, as a new file's review copy,
//! is passed over); an accepted deletion moves the file to the Trash and
//! removes its buffer: an editor's tab closes, and a lane's buffer is
//! retired ([`LaneBuffers::retire`]), every proposal on it detached until
//! the file is back.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use fe_buffer::{Buffer, BufferId, Origin};
use fe_editor::{BufferMut, BufferSet, changeset::FileNow};
use fe_gpui::EditorView;
use gpui::{App, Entity};

use crate::{
    lane_buffers::{self, LaneBuffers, SharedLaneBuffers},
    lane_record,
};

/// Buffers made for new files, not yet in an editor, and the buffers the
/// changeset asked to remove; and the lanes' buffers, lent with them.
#[derive(Default)]
pub(crate) struct Made {
    /// Each new file's path and buffer, until the workbench opens it.
    pub(crate) buffers: Vec<(PathBuf, Buffer)>,
    /// Buffers the changeset removed that an editor may still show.
    pub(crate) removed: Vec<BufferId>,
    /// The lanes' buffers, lent where no editor shows them, and where the
    /// files loaded go.
    pub(crate) lanes: Option<SharedLaneBuffers>,
    /// Files read by [`BufferSet::load`], by key, until the lanes hold
    /// them, as they do once the set is let go.
    loaded: Vec<(PathBuf, Buffer)>,
    /// Every buffer the changeset removed, kept after [`Made::removed`] is
    /// taken: one whose tab is yet to close holds no file.
    gone: Vec<BufferId>,
}

impl Made {
    /// Nothing made, lending `lanes`' buffers.
    pub(crate) fn lending(lanes: SharedLaneBuffers) -> Self {
        Self {
            lanes: Some(lanes),
            ..Self::default()
        }
    }
}

/// What the root of [`Editors`] lends besides [`Made`]: the lanes' buffers
/// no editor shows, and each editor's file, for [`BufferSet::load`].
struct Root<'a> {
    lent: Vec<(BufferId, BufferMut<'a>)>,
    /// The key and buffer of each lane buffer, lent or not.
    held: Vec<(PathBuf, BufferId)>,
    /// Each editor's file, as its model names it, and buffer.
    files: Vec<(PathBuf, BufferId)>,
}

/// The open editors' buffers, one nested guard per editor, and at the root
/// the lanes' buffers no editor shows and the buffers in [`Made`].
pub(crate) struct Editors<'a, 'b> {
    slot: Option<(BufferId, BufferMut<'a>)>,
    rest: Option<&'b mut (dyn BufferSet + 'b)>,
    made: Option<&'b mut Made>,
    root: Option<&'b mut Root<'a>>,
    /// Buffers every editor of which is read-only, as a pending new file's
    /// review copy is: never the user's text for the file.
    copies: Rc<[BufferId]>,
}

impl BufferSet for Editors<'_, '_> {
    fn buffer_mut(&mut self, id: BufferId) -> Option<&mut Buffer> {
        if self.slot.as_ref().is_some_and(|(held, _)| *held == id) {
            return self.slot.as_mut().map(|(_, guard)| &mut **guard);
        }
        if let Some(rest) = self.rest.as_deref_mut() {
            return rest.buffer_mut(id);
        }
        if let Some(root) = self.root.as_deref_mut()
            && let Some((_, guard)) = root.lent.iter_mut().find(|(held, _)| *held == id)
        {
            return Some(&mut **guard);
        }
        let made = self.made.as_deref_mut()?;
        (made.buffers.iter_mut())
            .chain(made.loaded.iter_mut())
            .find(|(_, buffer)| buffer.id() == id)
            .map(|(_, buffer)| buffer)
    }

    fn create(&mut self, path: &std::path::Path, text: &str) -> Option<BufferId> {
        if let Some(rest) = self.rest.as_deref_mut() {
            return rest.create(path, text);
        }
        // Typed into an empty buffer and marked unsaved, so it's dirty even
        // when empty: closing it asks, and saving makes the file.
        let mut buffer = Buffer::new("");
        buffer.edit([(0..0, text)], Origin::User);
        buffer.mark_unsaved();
        let id = buffer.id();
        (self.made.as_deref_mut()?)
            .buffers
            .push((path.to_owned(), buffer));
        Some(id)
    }

    fn remove(&mut self, id: BufferId) -> bool {
        if let Some(rest) = self.rest.as_deref_mut() {
            return rest.remove(id);
        }
        let Some(made) = self.made.as_deref_mut() else {
            return false;
        };
        match made
            .buffers
            .iter()
            .position(|(_, buffer)| buffer.id() == id)
        {
            Some(at) => {
                made.buffers.remove(at);
            }
            None => {
                made.removed.push(id);
                made.gone.push(id);
            }
        }
        true
    }

    fn load(&mut self, path: &Path) -> Option<BufferId> {
        if let Some(rest) = self.rest.as_deref_mut() {
            return rest.load(path);
        }
        if let Some(found) = self.held(path) {
            return Some(found);
        }
        let key = lane_buffers::key(path);
        let made = self.made.as_deref_mut()?;
        let buffer = lane_buffers::read(&key).ok()?;
        let id = buffer.id();
        made.loaded.push((key, buffer));
        Some(id)
    }

    /// The buffer that holds the file `path`, if any: an editor's, a
    /// lane's, one read for it, or a new file's made; not one the changeset
    /// has removed, whose tab is yet to close.
    fn held(&mut self, path: &Path) -> Option<BufferId> {
        if let Some(rest) = self.rest.as_deref_mut() {
            return rest.held(path);
        }
        let root = self.root.as_deref()?;
        let made = self.made.as_deref()?;
        let key = lane_buffers::key(path);
        let same = |file: &Path| file == path || lane_buffers::key(file) == key;
        (root.files.iter().find(|(file, _)| same(file)))
            .or_else(|| root.held.iter().find(|(held, _)| *held == key))
            .map(|(_, id)| *id)
            .or_else(|| {
                (made.loaded.iter().chain(&made.buffers))
                    .find(|(file, _)| same(file))
                    .map(|(_, buffer)| buffer.id())
            })
            .filter(|id| !made.gone.contains(id))
    }

    /// The buffer holding `path`, unsaved edits and all, else the disk; a
    /// read-only copy (a new file's own preview) is passed over for disk.
    fn file_now(&mut self, path: &Path) -> FileNow {
        match self.held(path).filter(|id| !self.copies.contains(id)) {
            Some(id) => (self.buffer_mut(id)).map_or(FileNow::Unknown, |buffer| {
                FileNow::Text(buffer.text().to_string())
            }),
            None => lane_record::disk_now(path),
        }
    }

    /// Deletes the file as the user has it: on disk, moved to the Trash (a
    /// deletion accepted by mistake can be taken back from there), and its
    /// buffer, an editor's or a lane's, removed with it, its tab closed; a
    /// file only an unsaved buffer holds is that buffer. Whether either was
    /// there to go.
    fn delete(&mut self, path: &Path) -> bool {
        let held = self.held(path);
        let on_disk = !matches!(lane_record::disk_now(path), FileNow::Absent);
        if on_disk {
            let trashed = (path.parent())
                .map(|folder| fe_project::fs_ops::trash(folder, &[path]))
                .unwrap_or_else(|| Err(std::io::ErrorKind::NotFound.into()));
            if let Err(error) = trashed {
                log::warn!("lanes: {}: {error}", path.display());
                return false;
            }
        }
        if let Some(id) = held {
            self.remove(id);
        }
        on_disk || held.is_some()
    }
}

/// Runs `f` over the buffers of `editors` (one guard per distinct buffer),
/// the lanes' buffers no editor of them shows, and `made`. No editor may be
/// being updated, nor the lanes' buffers borrowed. The files loaded are
/// the lanes' once `f` is done.
pub(crate) fn with_editors<R>(
    editors: &[Entity<EditorView>],
    made: &mut Made,
    cx: &mut App,
    f: impl FnOnce(&mut Editors<'_, '_>) -> R,
) -> R {
    let mut distinct: Vec<(BufferId, Entity<EditorView>)> = Vec::new();
    let mut files = Vec::new();
    let mut writable = Vec::new();
    for editor in editors {
        let view = editor.read(cx);
        let model = view.model();
        let id = model.buffer().id();
        if !view.is_read_only() {
            writable.push(id);
        }
        if distinct.iter().all(|(held, _)| *held != id) {
            distinct.push((id, editor.clone()));
            files.extend(model.path().map(|path| (path.to_owned(), id)));
        }
    }
    let shown: Vec<BufferId> = distinct.iter().map(|(id, _)| *id).collect();
    let copies: Rc<[BufferId]> = (shown.iter().copied())
        .filter(|id| !writable.contains(id))
        .collect();
    let editors: Vec<Entity<EditorView>> = distinct.into_iter().map(|(_, editor)| editor).collect();
    let lanes = made.lanes.clone();
    let result = {
        let mut held = lanes.as_ref().map(|lanes| lanes.borrow_mut());
        let lanes: Option<&mut LaneBuffers> = held.as_deref_mut();
        let keys = lanes.as_ref().map(|lanes| lanes.keys()).unwrap_or_default();
        let mut root = Root {
            lent: lanes.map(|lanes| lanes.lend(&shown)).unwrap_or_default(),
            held: keys,
            files,
        };
        let mut top = Editors {
            slot: None,
            rest: None,
            made: Some(made),
            root: Some(&mut root),
            copies,
        };
        descend(&editors, &mut top, cx, f)
    };
    if let Some(lanes) = lanes {
        let loaded = std::mem::take(&mut made.loaded);
        let mut lanes = lanes.borrow_mut();
        lanes.absorb(loaded);
        // A lane's buffer whose file was deleted through it goes, and the
        // proposals other lanes have on it are detached.
        lanes.retire(&made.gone);
    }
    result
}

fn descend<R>(
    editors: &[Entity<EditorView>],
    parent: &mut Editors<'_, '_>,
    cx: &mut App,
    f: impl FnOnce(&mut Editors<'_, '_>) -> R,
) -> R {
    let Some((first, rest)) = editors.split_first() else {
        return f(parent);
    };
    first.update(cx, |view, cx| {
        let guard = view.model_mut().buffer_mut();
        let id = guard.id();
        let copies = parent.copies.clone();
        let mut node = Editors {
            slot: Some((id, guard)),
            rest: Some(parent),
            made: None,
            root: None,
            copies,
        };
        descend(rest, &mut node, cx, f)
    })
}
