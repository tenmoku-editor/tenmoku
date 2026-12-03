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

use std::path::{Path, PathBuf};

use fe_buffer::{Buffer, BufferId, Origin};
use fe_editor::{BufferMut, BufferSet};
use fe_gpui::EditorView;
use gpui::{App, Entity};

use crate::lane_buffers::{self, LaneBuffers, SharedLaneBuffers};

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
            None => made.removed.push(id),
        }
        true
    }

    fn load(&mut self, path: &Path) -> Option<BufferId> {
        if let Some(rest) = self.rest.as_deref_mut() {
            return rest.load(path);
        }
        let root = self.root.as_deref_mut()?;
        let made = self.made.as_deref_mut()?;
        let key = lane_buffers::key(path);
        let editor =
            (root.files.iter()).find(|(file, _)| file == path || lane_buffers::key(file) == key);
        let found = (editor.or_else(|| root.held.iter().find(|(held, _)| *held == key)))
            .map(|(_, id)| *id)
            .or_else(|| {
                (made.loaded.iter())
                    .find(|(loaded, _)| *loaded == key)
                    .map(|(_, buffer)| buffer.id())
            });
        if found.is_some() {
            return found;
        }
        let buffer = lane_buffers::read(&key).ok()?;
        let id = buffer.id();
        made.loaded.push((key, buffer));
        Some(id)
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
    for editor in editors {
        let model = editor.read(cx).model();
        let id = model.buffer().id();
        if distinct.iter().all(|(held, _)| *held != id) {
            distinct.push((id, editor.clone()));
            files.extend(model.path().map(|path| (path.to_owned(), id)));
        }
    }
    let shown: Vec<BufferId> = distinct.iter().map(|(id, _)| *id).collect();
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
        };
        descend(&editors, &mut top, cx, f)
    };
    if let Some(lanes) = lanes {
        let loaded = std::mem::take(&mut made.loaded);
        lanes.borrow_mut().absorb(loaded);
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
        let mut node = Editors {
            slot: Some((id, guard)),
            rest: Some(parent),
            made: None,
            root: None,
        };
        descend(rest, &mut node, cx, f)
    })
}
