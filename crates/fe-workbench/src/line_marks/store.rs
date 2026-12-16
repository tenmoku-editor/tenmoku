//! What the stores of line marks share (breakpoints and bookmarks): one
//! store per canonical root, its state file's place and writes, and each
//! window handing the store its file editors.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs, io,
    marker::PhantomData,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use fe_gpui::EditorView;
use gpui::{App, AppContext as _, Context, Entity, EntityId, Global, WeakEntity};
use kiln_core::platform::{WriteOptions, write_atomic};
use kiln_l10n::verbatim;

use super::LineMarkHost;
use crate::Workbench;

/// The stores of one kind by canonical root, kept for the app's life. The
/// only strong handles to them are here and with callers: a window holds
/// its store weakly, as a closure outliving the app (a test app's
/// observers) would leak it.
struct Stores<S>(HashMap<PathBuf, Entity<S>>);

impl<S: 'static> Global for Stores<S> {}

impl<S> Default for Stores<S> {
    fn default() -> Self {
        Stores(HashMap::new())
    }
}

/// The store of the project at `root`, shared by every window on it, made
/// by `load` (given the canonical root) the first time.
pub(crate) fn for_root<S: 'static>(
    root: &Path,
    cx: &mut App,
    load: impl FnOnce(PathBuf, &mut Context<S>) -> S,
) -> Entity<S> {
    let root = crate::disk_sync::canonicalize(root);
    if let Some(store) = (cx.try_global::<Stores<S>>()).and_then(|stores| stores.0.get(&root)) {
        return store.clone();
    }
    let store = cx.new(|cx| load(root.clone(), cx));
    (cx.default_global::<Stores<S>>().0).insert(root, store.clone());
    store
}

/// Where the state files of `S` go, if not under the user's state
/// directory.
struct StateDir<S>(Option<PathBuf>, PhantomData<S>);

impl<S: 'static> Global for StateDir<S> {}

/// Keeps the state files of `S` under `dir` from now on, or nowhere for
/// `None`.
#[cfg(test)]
pub(crate) fn set_state_dir<S: 'static>(cx: &mut App, dir: Option<PathBuf>) {
    cx.set_global(StateDir::<S>(dir, PhantomData));
}

/// The state directory set for `S`, or the user's. Under test, none unless
/// set, so no test touches the user's.
pub(crate) fn state_dir<S: 'static>(cx: &App) -> Option<PathBuf> {
    match cx.try_global::<StateDir<S>>() {
        Some(StateDir(dir, _)) => dir.clone(),
        None if cfg!(test) => None,
        None => fe_config::paths::state_dir(),
    }
}

/// `<state_dir>/<folder>/<layout_key(root)>.json`.
pub(crate) fn state_file(state_dir: &Path, folder: &str, root: &Path) -> PathBuf {
    let mut name = kiln::core::layout::layout_key(root);
    name.push_str(verbatim!(".json"));
    state_dir.join(folder).join(name)
}

/// Hands the contents of the state file at `path`, if there is one, to
/// `take`. An error is why the file couldn't be read or taken in.
pub(crate) fn read_state(
    path: &Path,
    take: impl FnOnce(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    match fs::read(path) {
        Ok(bytes) => take(&bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// The writes of a state file, in order: each has a number, and one
/// older than the last written is dropped.
#[derive(Default)]
pub(crate) struct Writes {
    next: AtomicU64,
    written: Mutex<u64>,
}

impl Writes {
    pub(crate) fn number(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Writes `bytes` to `path` as write `number`, unless a later one is
    /// already written: through a temporary file beside it, synced and then
    /// renamed over it, making its folder first.
    pub(crate) fn write(&self, number: u64, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if *written > number {
            return Ok(());
        }
        let options = WriteOptions {
            create_dirs: true,
            ..WriteOptions::default()
        };
        write_atomic(path, bytes, options)?;
        *written = number;
        Ok(())
    }
}

/// Gives each window's workbench what `make` returns, run at once and then
/// as the workbench changes.
pub(crate) fn follow_workbenches<F>(
    cx: &mut App,
    make: impl Fn(&mut Context<Workbench>) -> F + 'static,
) where
    F: FnMut(&mut Workbench, &mut Context<Workbench>) + 'static,
{
    cx.observe_new(move |workbench: &mut Workbench, window, cx| {
        if window.is_none() {
            return;
        }
        let follow = Rc::new(RefCell::new(make(cx)));
        cx.observe_self({
            let follow = follow.clone();
            move |workbench, cx| {
                if let Ok(mut follow) = follow.try_borrow_mut() {
                    follow(workbench, cx);
                }
            }
        })
        .detach();
        if let Ok(mut follow) = follow.try_borrow_mut() {
            follow(workbench, cx);
        }
    })
    .detach();
}

/// A window's part: the root it hands editors to the store of, and the
/// editors it handed, each with what its owner keeps for it.
pub(crate) struct Handed<S, E = ()> {
    root: Option<PathBuf>,
    store: Option<WeakEntity<S>>,
    editors: HashMap<EntityId, (WeakEntity<EditorView>, E)>,
}

impl<S, E> Default for Handed<S, E> {
    fn default() -> Self {
        Handed {
            root: None,
            store: None,
            editors: HashMap::new(),
        }
    }
}

/// What [`Handed::follow`] did.
pub(crate) struct Followed<S, E> {
    /// The root changed, to this root's store if it has one.
    pub(crate) moved: Option<Option<Entity<S>>>,
    /// Taken back from the store, and still alive.
    pub(crate) gone: Vec<(Entity<EditorView>, E)>,
    /// Handed to the store just now.
    pub(crate) new: Vec<Entity<EditorView>>,
}

impl<S: LineMarkHost, E: Default> Handed<S, E> {
    /// Hands `root`'s store (`for_root`) the editors new among `editors`,
    /// and takes back those gone, every one as the root changes.
    pub(crate) fn follow(
        &mut self,
        root: Option<PathBuf>,
        editors: Vec<Entity<EditorView>>,
        for_root: fn(&Path, &mut App) -> Entity<S>,
        cx: &mut App,
    ) -> Followed<S, E> {
        let mut followed = Followed {
            moved: None,
            gone: Vec::new(),
            new: Vec::new(),
        };
        if root != self.root {
            let ids = self.editors.keys().copied().collect();
            self.take_back(ids, &mut followed.gone, cx);
            let store = root.as_deref().map(|root| for_root(root, cx));
            self.store = store.as_ref().map(Entity::downgrade);
            self.root = root;
            followed.moved = Some(store);
        }
        let Some(store) = self.store() else {
            return followed;
        };
        let gone = (self.editors.keys())
            .filter(|id| !editors.iter().any(|editor| editor.entity_id() == **id))
            .copied()
            .collect();
        self.take_back(gone, &mut followed.gone, cx);
        for editor in editors {
            if self.editors.contains_key(&editor.entity_id()) {
                continue;
            }
            let handed = (editor.downgrade(), E::default());
            self.editors.insert(editor.entity_id(), handed);
            store.update(cx, |store, cx| store.attach_editor(&editor, cx));
            followed.new.push(editor);
        }
        followed
    }

    fn take_back(
        &mut self,
        ids: Vec<EntityId>,
        gone: &mut Vec<(Entity<EditorView>, E)>,
        cx: &mut App,
    ) {
        let store = self.store();
        for id in ids {
            let Some((editor, kept)) = self.editors.remove(&id) else {
                continue;
            };
            let Some(editor) = editor.upgrade() else {
                continue;
            };
            if let Some(store) = &store {
                store.update(cx, |store, cx| store.detach_editor(&editor, cx));
            }
            gone.push((editor, kept));
        }
    }

    /// The root's store.
    pub(crate) fn store(&self) -> Option<Entity<S>> {
        self.store.as_ref().and_then(WeakEntity::upgrade)
    }

    /// The ids of the editors handed.
    pub(crate) fn ids(&self) -> Vec<EntityId> {
        self.editors.keys().copied().collect()
    }

    /// Editor `id`, if it was handed, and what's kept for it.
    pub(crate) fn get_mut(&mut self, id: EntityId) -> Option<(&WeakEntity<EditorView>, &mut E)> {
        (self.editors.get_mut(&id)).map(|(editor, kept)| (&*editor, kept))
    }
}
