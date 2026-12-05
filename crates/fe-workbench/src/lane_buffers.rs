//! One buffer per path for every lane (docs/designs/agent-lanes.md § What a
//! lane owns): [`LaneBuffers`], in each window's [`LaneStore`], holds the
//! one [`Buffer`] every lane and every editor uses for a file, by its
//! identity ([`key`], resolved as `chat_apply::locate` resolves a block's
//! file).
//!
//! - **A lane needing a file** ([`Workbench::lane_buffer`]) takes the open
//!   editor's buffer, or reads the file into a buffer held here with no
//!   editor. So two lanes proposing on one unopened file propose against
//!   one [`BufferId`], and accepting one's hunk stales the other's by the
//!   usual rule. A background lane never opens a tab.
//! - **An editor opened on the file** takes that buffer (`open.rs`'s
//!   [`crate::open::lane_model`], which the panes ask), and every lane's
//!   proposals on it.
//! - **An editorless buffer is always clean**: the file's text from disk,
//!   following disk changes as a clean open buffer does (`disk_sync.rs`
//!   checks it with the open editors' buffers), its hunks going stale by
//!   the usual rules. Accepting a hunk on it
//!   ([`Workbench::decide_lane_hunk`]) first opens the file in a tab of the
//!   active pane, unfocused, so the dirty buffer has an editor from the
//!   moment it is dirty, and saving, hot exit and the close prompt work as
//!   for any tab. Rejecting doesn't dirty, so opens nothing.
//!   Accepting a file or a turn in the AI Changes panel opens the tabs of
//!   its files on such buffers first, the same way
//!   ([`Workbench::open_lane_tabs_to_accept`]).
//! - **The last editor closing** (a tab's, or a diff view's working side's:
//!   `git_diff`'s [`Workbench::file_editors`]) runs the close prompt as for
//!   any tab; then the lanes' undecided hunks on the buffer are detached
//!   with its text as their base (`lane_record.rs`'s
//!   [`PatchChange::detach`](crate::lane_record::PatchChange::detach)):
//!   kept with their proposal if made outside a turn, with their turn
//!   otherwise, and written to the record so. The buffer goes. Opening the
//!   file again, a lane needing it, or the record of detached hunks
//!   arriving while the file is open restores them onto the text then
//!   ([`PatchChange::restore`](crate::lane_record::PatchChange::restore)):
//!   what the user saved, or the disk's if they discarded, so hunks over
//!   discarded edits come back stale. A turn's file is rebound first,
//!   where its hunks stand as they stood
//!   ([`crate::lanes::follow_turn_file`]).
//! - **A rename or Save As** in the editor of a held buffer moves it to the
//!   file it's now, with its proposals made outside a turn; one held for
//!   that file with no editor gives way, its hunks detached to restore onto
//!   the moved buffer.
//!
//! The buffers are lent to changesets with the editors' through
//! [`crate::ai_changes_buffers::Made`], and loaded for them through
//! [`BufferSet::load`] ([`fe_editor::Changeset::follow`]).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    rc::Rc,
};

use fe_buffer::{
    Buffer, BufferId, BufferSnapshot, HunkId, HunkStatus, ProposalError, ProposedChange,
};
use fe_editor::{BufferMut, EditorModel};
use fe_gpui::EditorView;
use gpui::{App, Context, Entity, Global, WeakEntity, WindowId};

use crate::{Workbench, lanes::LaneStore};
use fe_editor::lane::LaneId;

/// An editor, and the lanes' proposals on its buffer it doesn't show yet.
type Attach = (Entity<EditorView>, Vec<Rc<RefCell<ProposedChange>>>);

/// The lane buffers a window's store holds, shared with the changesets
/// that borrow them.
pub(crate) type SharedLaneBuffers = Rc<RefCell<LaneBuffers>>;

/// The one buffer for each file a lane uses (see the module docs).
#[derive(Default)]
pub(crate) struct LaneBuffers {
    held: Vec<Held>,
}

struct Held {
    /// Its file's identity ([`key`]).
    key: PathBuf,
    /// A model over the buffer: the one read with no editor, or a split of
    /// an editor's.
    model: EditorModel,
    /// The model's path as last seen: an editor's rename or Save As moves
    /// the buffer to another file.
    path: Option<PathBuf>,
    /// Whether an editor has shown it: once none does, it goes.
    shown: bool,
    /// Whether it was held since the lanes last followed the editors: it
    /// stays for its lane to propose on, though nothing is on it yet.
    fresh: bool,
    /// Whether its file was deleted through it (an accepted deletion): it
    /// holds no file now, and goes when the lanes next follow the editors,
    /// the proposals on it detached, to come back on the file's next
    /// buffer.
    retired: bool,
}

/// The identity of the file at `path`, by which its one buffer is found:
/// as a save to it would write ([`crate::open::file_identity`]), else the
/// path as it is.
pub(crate) fn key(path: &Path) -> PathBuf {
    crate::open::file_identity(path).unwrap_or_else(|| path.to_owned())
}

/// The file at `key` read into a buffer, stamped, for a lane.
///
/// # Errors
/// The read's, and [`io::ErrorKind::NotFound`] for a missing file.
pub(crate) fn read(key: &Path) -> io::Result<Buffer> {
    crate::loader::read(key.to_owned())?.ok_or_else(|| io::ErrorKind::NotFound.into())
}

impl LaneBuffers {
    pub(crate) fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The buffer held for the file `key` is.
    pub(crate) fn buffer(&self, key: &Path) -> Option<BufferId> {
        (self.held.iter())
            .find(|held| held.key == key && !held.retired)
            .map(|held| held.model.buffer().id())
    }

    /// Whether it holds `buffer`.
    pub(crate) fn holds(&self, buffer: BufferId) -> bool {
        self.find(buffer).is_some()
    }

    fn find(&self, buffer: BufferId) -> Option<&Held> {
        (self.held.iter()).find(|held| held.model.buffer().id() == buffer)
    }

    /// The file and buffer of each buffer held, but those retired.
    pub(crate) fn keys(&self) -> Vec<(PathBuf, BufferId)> {
        (self.held.iter())
            .filter(|held| !held.retired)
            .map(|held| (held.key.clone(), held.model.buffer().id()))
            .collect()
    }

    /// Retires each of `buffers` held: their files were deleted through
    /// them ([`Held::retired`]).
    pub(crate) fn retire(&mut self, buffers: &[BufferId]) {
        for held in &mut self.held {
            held.retired |= buffers.contains(&held.model.buffer().id());
        }
    }

    /// The file `buffer` is held for.
    pub(crate) fn key_of(&self, buffer: BufferId) -> Option<&Path> {
        self.find(buffer).map(|held| held.key.as_path())
    }

    /// `buffer` as it is now, if it's held.
    pub(crate) fn snapshot(&self, buffer: BufferId) -> Option<BufferSnapshot> {
        self.find(buffer)
            .map(|held| held.model.buffer().current().clone())
    }

    /// Reads the model held over `buffer`, if one is.
    pub(crate) fn with_model<R>(
        &self,
        buffer: BufferId,
        read: impl FnOnce(&EditorModel) -> R,
    ) -> Option<R> {
        self.find(buffer).map(|held| read(&held.model))
    }

    /// Changes the model held over `buffer`, if one is.
    pub(crate) fn with_model_mut<R>(
        &mut self,
        buffer: BufferId,
        update: impl FnOnce(&mut EditorModel) -> R,
    ) -> Option<R> {
        (self.held.iter_mut())
            .find(|held| held.model.buffer().id() == buffer)
            .map(|held| update(&mut held.model))
    }

    /// Holds `model`'s buffer for the file `key`, unless one is held for
    /// it: the buffer then held.
    fn hold(&mut self, key: PathBuf, model: EditorModel, shown: bool) -> BufferId {
        if let Some(id) = self.buffer(&key) {
            return id;
        }
        let id = model.buffer().id();
        let path = model.path().map(Path::to_owned);
        self.held.push(Held {
            key,
            model,
            path,
            shown,
            fresh: true,
            retired: false,
        });
        id
    }

    /// Moves the buffer held as `buffer` to the file `key`: the one held
    /// for that file before, if another, goes and is given back.
    fn rekey(&mut self, buffer: BufferId, key: PathBuf) -> Option<Held> {
        let displaced = (self.held)
            .extract_if(.., |held| {
                held.key == key && held.model.buffer().id() != buffer
            })
            .next();
        if let Some(held) = (self.held.iter_mut()).find(|held| held.model.buffer().id() == buffer) {
            held.key = key;
            held.fresh = true;
        }
        displaced
    }

    /// Holds each file loaded through a changeset ([`BufferSet::load`]),
    /// by its key, with no editor.
    ///
    /// [`BufferSet::load`]: fe_editor::BufferSet::load
    pub(crate) fn absorb(&mut self, loaded: Vec<(PathBuf, Buffer)>) {
        for (key, buffer) in loaded {
            let model = EditorModel::new(buffer, Some(key.clone()));
            self.hold(key, model, false);
        }
    }

    /// A model over the buffer of the file `key` for an editor that opens
    /// it, which takes the buffer from then on: shown once the lanes see
    /// the editor ([`Workbench::sync_lane_buffers`]), so a model taken for
    /// a viewer, which makes no editor, leaves it editorless.
    fn take_for_editor(&self, key: &Path) -> Option<EditorModel> {
        let held = self.held.iter().find(|held| held.key == key)?;
        Some(held.model.split())
    }

    /// The guards of the buffers held but `shown` (those an editor lends),
    /// to lend to a changeset.
    pub(crate) fn lend(&mut self, shown: &[BufferId]) -> Vec<(BufferId, BufferMut<'_>)> {
        (self.held.iter_mut())
            .filter(|held| !shown.contains(&held.model.buffer().id()))
            .map(|held| {
                let guard = held.model.buffer_mut();
                (guard.id(), guard)
            })
            .collect()
    }
}

// --- Each window's store, for the panes and the editors -----------------------

/// Each window's lane store and workbench, for a pane opening a file and an
/// editor opening or closing.
#[derive(Default)]
struct Windows(HashMap<WindowId, (WeakEntity<LaneStore>, WeakEntity<Workbench>)>);

impl Global for Windows {}

/// Notes each workbench's store by its window, and follows the editors
/// made and released: one on a file a lane has work on takes it up, and
/// the last one of a buffer closing detaches its hunks.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workbench: &mut Workbench, window, cx| {
        let Some(window) = window else {
            return;
        };
        let entry = (workbench.lanes.downgrade(), cx.weak_entity());
        let windows = &mut cx.default_global::<Windows>().0;
        windows.retain(|_, (store, _)| store.upgrade().is_some());
        windows.insert(window.window_handle().window_id(), entry);
    })
    .detach();
    cx.observe_new(|editor: &mut EditorView, window, cx| {
        let Some(window) = window else {
            return;
        };
        if editor.model().path().is_none() {
            return;
        }
        let Some((_, workbench)) = (cx.try_global::<Windows>())
            .and_then(|windows| windows.0.get(&window.window_handle().window_id()))
            .cloned()
        else {
            return;
        };
        let opened = cx.weak_entity();
        let (shown, released) = (workbench.clone(), workbench);
        // Once it's in its pane, and nothing is being updated.
        cx.defer(move |cx| {
            (shown.update(cx, |workbench, cx| {
                workbench.lane_editor_opened(&opened, cx)
            }))
            .ok();
        });
        cx.on_release(move |_, cx| {
            cx.defer(move |cx| {
                (released.update(cx, |workbench, cx| workbench.lane_editor_closed(cx))).ok();
            })
        })
        .detach();
    })
    .detach();
}

/// The model an editor opening `path` in `window` takes: one over the
/// buffer a lane holds for the file, if one does.
pub(crate) fn model_for(path: &Path, window: WindowId, cx: &App) -> Option<EditorModel> {
    let (store, _) = cx.try_global::<Windows>()?.0.get(&window)?;
    let store = store.upgrade()?;
    let buffers = store.read(cx).buffers().clone();
    if buffers.borrow().is_empty() {
        return None;
    }
    let key = key(path);
    buffers.borrow().take_for_editor(&key)
}

// --- The workbench's part ------------------------------------------------------

impl Workbench {
    /// The lanes' buffers.
    pub(crate) fn lane_buffers(&self, cx: &App) -> SharedLaneBuffers {
        self.lanes.read(cx).buffers().clone()
    }

    /// Each buffer the lanes hold that no editor shows, with its file's
    /// key: what `disk_sync.rs` checks with the open editors' buffers.
    pub(crate) fn editorless_lane_buffers(&self, cx: &App) -> Vec<(BufferId, PathBuf)> {
        let buffers = self.lane_buffers(cx);
        if buffers.borrow().is_empty() {
            return Vec::new();
        }
        let shown: HashSet<BufferId> = (self.file_editors(cx).iter())
            .map(|editor| editor.read(cx).model().buffer().id())
            .collect();
        let mut keys = buffers.borrow().keys();
        keys.retain(|(_, buffer)| !shown.contains(buffer));
        (keys.into_iter())
            .map(|(key, buffer)| (buffer, key))
            .collect()
    }

    /// The editors showing `buffer`: tabs', and diff views' working sides.
    fn lane_editors(&self, buffer: BufferId, cx: &App) -> Vec<Entity<EditorView>> {
        let mut editors = self.file_editors(cx);
        editors.retain(|editor| editor.read(cx).model().buffer().id() == buffer);
        editors
    }

    /// An open editor showing `buffer`, if one does.
    fn lane_editor(&self, buffer: BufferId, cx: &App) -> Option<Entity<EditorView>> {
        self.lane_editors(buffer, cx).into_iter().next()
    }

    /// A tab's editor showing `buffer`, if one does: what saving, hot exit
    /// and the close prompt see, which a diff view's working side isn't.
    fn lane_tab(&self, buffer: BufferId, cx: &App) -> Option<Entity<EditorView>> {
        (self.open_editors(cx).into_iter())
            .find(|editor| editor.read(cx).model().buffer().id() == buffer)
    }

    /// A model over the buffer a lane holds for the file at `path`, for a
    /// diff view of the file to edit (`git_diff`'s working side).
    pub(crate) fn lane_model(&self, path: &Path, cx: &App) -> Option<EditorModel> {
        let buffers = self.lane_buffers(cx);
        if buffers.borrow().is_empty() {
            return None;
        }
        let key = key(path);
        buffers.borrow().take_for_editor(&key)
    }

    /// Whether the lanes have work on the file `same` names other than on
    /// `buffer`: a buffer they hold for it, hunks detached of it, or a new
    /// file they propose there, still pending. A Save
    /// As of `buffer` there is refused, as one over a file open in another
    /// tab is (`Workbench::uses_file`): that work would be left on text the
    /// save replaced, or follow a file that's another now.
    pub(crate) fn lanes_use_file(
        &self,
        same: &dyn Fn(&Path) -> bool,
        buffer: BufferId,
        cx: &App,
    ) -> bool {
        let buffers = self.lane_buffers(cx);
        let held = (buffers.borrow().held.iter()).any(|held| {
            held.model.buffer().id() != buffer
                && (same(&held.key) || held.path.as_deref().is_some_and(same))
        });
        let shown = (self.ai_changes.as_ref()).filter(|state| state.lane.is_some());
        let shown_detached = (shown.into_iter())
            .flat_map(|state| state.changeset.detached().map(|(path, ..)| key(path)));
        let shown_new = (shown.into_iter())
            .flat_map(|state| state.changeset.pending_new_files().map(Path::to_owned));
        let store = self.lanes.read(cx);
        let mut detached = (store.detached_keys().into_iter()).chain(shown_detached);
        let mut new = (store.pending_new_files().into_iter()).chain(shown_new);
        held || detached.any(|key| same(&key)) || new.any(|path| same(&path))
    }

    /// The one buffer of the file at `path`, for a lane that needs it, and
    /// the file's key: the one held for it, else an open editor's (a tab's
    /// or a diff view's), else the file read into a buffer held with no
    /// editor. Detached hunks of the file are restored onto it.
    ///
    /// # Errors
    /// The file's read, if it had to be read.
    pub(crate) fn lane_buffer(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> io::Result<(BufferId, PathBuf)> {
        let key = key(path);
        let buffers = self.lane_buffers(cx);
        if let Some(id) = buffers.borrow().buffer(&key) {
            return Ok((id, key));
        }
        let open = (self.file_editors(cx).into_iter()).find(|editor| {
            (editor.read(cx).model().path())
                .is_some_and(|open| open == path || self::key(open) == key)
        });
        let id = match open {
            Some(editor) => {
                let model = editor.read(cx).model().split();
                buffers.borrow_mut().hold(key.clone(), model, true)
            }
            None => {
                let model = EditorModel::new(read(&key)?, Some(key.clone()));
                buffers.borrow_mut().hold(key.clone(), model, false)
            }
        };
        self.sync_lane_buffers(cx);
        Ok((id, key))
    }

    /// `buffer` as it is now: its editor's, else the lanes' copy.
    fn lane_snapshot(&self, buffer: BufferId, cx: &App) -> Option<BufferSnapshot> {
        match self.lane_editor(buffer, cx) {
            Some(editor) => Some(editor.read(cx).model().buffer().current().clone()),
            None => self.lane_buffers(cx).borrow().snapshot(buffer),
        }
    }

    /// Lane `id` proposes `make`'s change to the file at `path`, on its one
    /// buffer ([`Workbench::lane_buffer`]), outside a turn: shown in every
    /// editor of it, and counted. Opens no tab.
    ///
    /// # Errors
    /// The file's read, if it had to be read.
    #[allow(dead_code)] // `lane.propose` and the agent hosts (cards 19, 20) call it.
    pub(crate) fn lane_propose(
        &mut self,
        id: LaneId,
        path: &Path,
        make: impl FnOnce(&BufferSnapshot) -> ProposedChange,
        cx: &mut Context<Self>,
    ) -> io::Result<Rc<RefCell<ProposedChange>>> {
        let (buffer, key) = self.lane_buffer(path, cx)?;
        let snapshot = self
            .lane_snapshot(buffer, cx)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let proposal = Rc::new(RefCell::new(make(&snapshot)));
        self.lanes.update(cx, |store, _| {
            store.adopt(id, buffer, Some(key), proposal.clone())
        });
        let editors = self.lane_editors(buffer, cx);
        self.show_lane_proposals(&editors, cx);
        self.sync_lanes(cx);
        Ok(proposal)
    }

    /// Accepts or rejects hunk `hunk` of lane `id`'s proposals made outside
    /// a turn. Accepting one on a buffer no editor shows first opens its
    /// file in a tab of the active pane, unfocused, then accepts it there,
    /// so the buffer has an editor from the moment it's dirty. Rejecting
    /// opens nothing.
    ///
    /// # Errors
    /// [`ProposalError::NotPending`] if the lane has no such hunk
    /// undecided, [`ProposalError::Stale`] if its text moved.
    #[allow(dead_code)] // `agent.review_lane` (card 19) decides through it.
    pub(crate) fn decide_lane_hunk(
        &mut self,
        id: LaneId,
        hunk: HunkId,
        accept: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), ProposalError> {
        let loose = self.lanes.read(cx).loose_of(id);
        let found = loose.into_iter().find(|(buffer, proposal)| {
            (self.lane_snapshot(*buffer, cx)).is_some_and(|snapshot| {
                proposal
                    .borrow()
                    .hunks(&snapshot)
                    .iter()
                    .any(|h| h.id == hunk)
            })
        });
        let Some((buffer, proposal)) = found else {
            return Err(ProposalError::NotPending);
        };
        // An accept dirties the buffer: a tab has it first, not only a
        // diff view's working side.
        let editor = match accept {
            true => match self.lane_tab(buffer, cx) {
                Some(editor) => editor,
                None => (self.open_lane_tab(buffer, cx)).ok_or(ProposalError::NotPending)?,
            },
            false => match self.lane_editor(buffer, cx) {
                Some(editor) => editor,
                None => {
                    proposal.borrow_mut().reject(hunk)?;
                    self.sync_lanes(cx);
                    return Ok(());
                }
            },
        };
        self.sync_lane_buffers(cx);
        let decided = editor.update(cx, |editor, cx| {
            if !(editor.proposals().iter()).any(|shown| Rc::ptr_eq(shown, &proposal)) {
                let mut proposals = editor.proposals().to_vec();
                proposals.push(proposal.clone());
                editor.set_proposals(proposals, cx);
            }
            match accept {
                true => editor.accept_hunk(hunk, cx).map(drop),
                false => editor.reject_hunk(hunk, cx),
            }
        });
        let decided = match decided {
            Err(ProposalError::NoChange) => Ok(()),
            decided => decided,
        };
        self.sync_lanes(cx);
        decided
    }

    /// Before a file or a turn is accepted in the AI Changes panel: each of
    /// `proposals` with a hunk pending on a buffer the lanes hold with no
    /// editor has its file opened in a tab of the active pane, unfocused,
    /// so the buffer the accept dirties has an editor.
    pub(crate) fn open_lane_tabs_to_accept(
        &mut self,
        proposals: Vec<(BufferId, Rc<RefCell<ProposedChange>>)>,
        cx: &mut Context<Self>,
    ) {
        let buffers = self.lane_buffers(cx);
        let pending: Vec<BufferId> = (proposals.into_iter())
            .filter(|(buffer, proposal)| {
                (buffers.borrow().snapshot(*buffer)).is_some_and(|snapshot| {
                    (proposal.borrow().hunks(&snapshot).iter())
                        .any(|hunk| hunk.status == HunkStatus::Pending)
                })
            })
            .map(|(buffer, _)| buffer)
            .collect();
        self.open_lane_tabs(pending, cx);
    }

    /// Before `buffers` are edited for the user (an accept, or Revert
    /// Turn): each the lanes hold that no tab shows (no editor, or only a
    /// diff view's working side) has its file opened in a tab of the active
    /// pane, unfocused, so the buffer the edit dirties has a tab, and
    /// saving, hot exit and the close prompt see it.
    pub(crate) fn open_lane_tabs(
        &mut self,
        buffers: impl IntoIterator<Item = BufferId>,
        cx: &mut Context<Self>,
    ) {
        let held = self.lane_buffers(cx);
        let mut opened = HashSet::new();
        for buffer in buffers {
            if !held.borrow().holds(buffer) || !opened.insert(buffer) {
                continue;
            }
            if self.lane_tab(buffer, cx).is_none() {
                self.open_lane_tab(buffer, cx);
            }
        }
    }

    /// Opens the lanes' editorless `buffer` in a new tab of the active pane,
    /// shown but unfocused, with every lane's proposals on it: the editor.
    fn open_lane_tab(
        &mut self,
        buffer: BufferId,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorView>> {
        let model = {
            let buffers = self.lane_buffers(cx);
            let buffers = buffers.borrow();
            let key = buffers.key_of(buffer)?.to_owned();
            buffers.take_for_editor(&key)?
        };
        let pane = self.pane().clone();
        pane.update(cx, |pane, cx| pane.add(model, cx));
        let editor = self.lane_tab(buffer, cx)?;
        self.sync_lane_buffers(cx);
        self.show_lane_proposals(std::slice::from_ref(&editor), cx);
        Some(editor)
    }

    /// `opened`, an editor just made: the lanes follow it (a lane's
    /// detached work on its file is restored onto its buffer), and every
    /// lane's proposals on its buffer are shown in it, a split's or another
    /// pane's view of an open buffer too.
    fn lane_editor_opened(&mut self, opened: &WeakEntity<EditorView>, cx: &mut Context<Self>) {
        let Some(editor) = opened.upgrade() else {
            return;
        };
        let store = self.lanes.read(cx);
        if store.buffers().borrow().is_empty() && !self.any_lane_work(cx) {
            return;
        }
        self.sync_lanes(cx);
        self.show_lane_proposals(std::slice::from_ref(&editor), cx);
    }

    /// Whether any lane has work a buffer could take: its buffers'
    /// proposals, or detached hunks.
    fn any_lane_work(&self, cx: &App) -> bool {
        let store = self.lanes.read(cx);
        !store.referenced().is_empty()
            || store.has_detached_hunks()
            || (self.ai_changes.as_ref()).is_some_and(|state| {
                state.lane.is_some() && state.changeset.detached().next().is_some()
            })
    }

    /// An editor of a file went: if it was the last of a lane's buffer, the
    /// buffer's hunks detach and it goes.
    fn lane_editor_closed(&mut self, cx: &mut Context<Self>) {
        if !self.lane_buffers(cx).borrow().is_empty() {
            self.sync_lanes(cx);
        }
    }

    /// The shown turn, if it's a lane's.
    fn lane_turn_shown(&mut self) -> Option<&mut crate::ai_changes_panel::AiChanges> {
        self.ai_changes
            .as_mut()
            .filter(|state| state.lane.is_some())
    }

    /// Follows the open editors (tabs', and diff views' working sides) with
    /// the lanes' buffers: each buffer a lane's work is on that an editor
    /// shows is held, as is one of a file with detached hunks; one moved
    /// to another file by its editor follows; one the last editor of closed
    /// has its lanes' hunks detached, with its text as base, and goes; one
    /// with no editor and nothing on it goes; one of a file with detached
    /// hunks gets them back, shown in its editors. Counts nothing:
    /// [`Workbench::sync_lanes`] runs it first.
    pub(crate) fn sync_lane_buffers(&mut self, cx: &mut Context<Self>) {
        // An API chat's proposal detached, then handed in: its changeset
        // takes what was detached.
        let shown = self.ai_changes.as_mut().map(|state| &mut state.changeset);
        self.lanes
            .update(cx, |store, _| store.hand_over_chat_detached(shown));
        let editors = self.file_editors(cx);
        let buffers = self.lane_buffers(cx);
        let mut referenced = self.lanes.read(cx).referenced();
        let mut detached = self.lanes.read(cx).detached_keys();
        if let Some(state) = self.lane_turn_shown() {
            referenced.extend(state.changeset.buffers());
            detached.extend(state.changeset.detached().map(|(path, ..)| key(path)));
        }
        if buffers.borrow().is_empty() && referenced.is_empty() && detached.is_empty() {
            return;
        }
        // Each lane's buffer an editor shows is held, a split of it, as is
        // one of a file with detached hunks.
        let shown: HashSet<BufferId> = (editors.iter())
            .map(|editor| editor.read(cx).model().buffer().id())
            .collect();
        for editor in &editors {
            let model = editor.read(cx).model();
            let id = model.buffer().id();
            if buffers.borrow().holds(id) {
                continue;
            }
            let Some(path) = model.path() else {
                continue;
            };
            let key = match referenced.contains(&id) {
                true => Some(key(path)),
                false if detached.is_empty() => None,
                false => Some(key(path)).filter(|key| detached.contains(key)),
            };
            if let Some(key) = key {
                let held = model.split();
                buffers.borrow_mut().hold(key, held, true);
            }
        }
        // A buffer its editor renamed or saved as another file follows it.
        let moved: Vec<(BufferId, PathBuf, PathBuf)> = {
            let mut buffers = buffers.borrow_mut();
            (buffers.held.iter_mut())
                .filter_map(|held| {
                    let path = held.model.path().map(Path::to_owned);
                    if path == held.path {
                        return None;
                    }
                    held.path = path;
                    let path = held.path.clone()?;
                    let key = key(&path);
                    (key != held.key).then(|| (held.model.buffer().id(), key, path))
                })
                .collect()
        };
        let mut gone: Vec<Held> = Vec::new();
        for (id, key, path) in moved {
            gone.extend(buffers.borrow_mut().rekey(id, key.clone()));
            self.lanes
                .update(cx, |store, _| store.rename_buffer(id, &key, &path));
            if let Some(state) = self.lane_turn_shown() {
                state.changeset.rename_buffer(id, &path);
            }
        }
        // The buffers whose last editor closed, and those nothing needs.
        {
            let mut buffers = buffers.borrow_mut();
            for held in &mut buffers.held {
                held.shown |= shown.contains(&held.model.buffer().id());
            }
            gone.extend((buffers.held).extract_if(.., |held| {
                let id = held.model.buffer().id();
                let closed = held.shown && !shown.contains(&id);
                let unused = !referenced.contains(&id) && !detached.contains(&held.key);
                closed || (unused && !held.fresh) || (held.retired && !shown.contains(&id))
            }));
        }
        let mut detaching = false;
        for held in gone {
            let id = held.model.buffer().id();
            if shown.contains(&id) || !(referenced.contains(&id)) {
                continue;
            }
            let snapshot = held.model.buffer().current().clone();
            self.lanes
                .update(cx, |store, _| store.detach_buffer(id, &held.key, &snapshot));
            if let Some(state) = self.lane_turn_shown() {
                state.changeset.detach(id, &snapshot);
            }
            detaching = true;
        }
        if detaching {
            detached = self.lanes.read(cx).detached_keys();
            if let Some(state) = self.lane_turn_shown() {
                detached.extend(state.changeset.detached().map(|(path, ..)| key(path)));
            }
        }
        // The buffers of files with detached hunks get them back.
        let restoring: Vec<(PathBuf, BufferId)> = {
            let mut buffers = buffers.borrow_mut();
            (buffers.held.iter_mut())
                .filter_map(|held| {
                    std::mem::take(&mut held.fresh);
                    (detached.contains(&held.key))
                        .then(|| (held.key.clone(), held.model.buffer().id()))
                })
                .collect()
        };
        let open = self.file_editors(cx);
        let mut relist = false;
        for (key, id) in restoring {
            // The turns' first, then the proposals made outside one.
            self.lanes.update(cx, |store, cx| {
                store.restore_detached_turns(&key, id, &open, cx)
            });
            if let Some(state) = self.lane_turn_shown() {
                let before = state.changeset.detached().count();
                crate::lanes::restore_turn(state, &key, id, &open, cx);
                relist |= state.changeset.detached().count() != before;
            }
            let Some(snapshot) = self.lane_snapshot(id, cx) else {
                continue;
            };
            self.lanes
                .update(cx, |store, _| store.restore_detached(&key, id, &snapshot));
            let editors = self.lane_editors(id, cx);
            self.show_lane_proposals(&editors, cx);
        }
        // The panel lists the turn it shows as it came back, with no
        // editor of it to say so.
        if relist {
            self.list_ai_changes(cx);
        }
    }

    /// Shows in each of `editors` every lane's proposals on its buffer that
    /// it doesn't show yet, the shown turn's among them if it's a lane's:
    /// an editor that has just been made, or the editors of a buffer a lane
    /// just proposed on or got detached hunks back on. Proposals an editor
    /// dropped since aren't brought back otherwise.
    fn show_lane_proposals(&mut self, editors: &[Entity<EditorView>], cx: &mut Context<Self>) {
        let store = self.lanes.read(cx);
        let turn = (self.ai_changes.as_ref()).filter(|state| state.lane.is_some());
        let attach: Vec<Attach> = (editors.iter())
            .filter_map(|editor| {
                let view = editor.read(cx);
                let buffer = view.model().buffer().id();
                let mut on = store.proposals_on(buffer);
                on.extend(
                    (turn.into_iter())
                        .flat_map(|state| state.changeset.proposals())
                        .filter(|(_, held, _)| *held == buffer)
                        .map(|(_, _, proposal)| proposal.clone()),
                );
                let shown = view.proposals();
                let missing: Vec<_> = (on.into_iter())
                    .filter(|proposal| !shown.iter().any(|shown| Rc::ptr_eq(shown, proposal)))
                    .collect();
                (!missing.is_empty()).then(|| (editor.clone(), missing))
            })
            .collect();
        for (editor, missing) in attach {
            editor.update(cx, |editor, cx| {
                let mut proposals = editor.proposals().to_vec();
                proposals.extend(missing);
                editor.set_proposals(proposals, cx);
            });
        }
    }
}

#[cfg(test)]
#[path = "lane_buffers_tests.rs"]
mod lane_buffers_tests;
