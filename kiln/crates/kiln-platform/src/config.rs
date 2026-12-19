// SPDX-License-Identifier: Apache-2.0

//! The config service: watches an app's config files with one
//! [`ConfigWatcher`], and its directories, such as the extensions
//! directory, with one [`TreeWatcher`], and applies each change on the main
//! thread, so every window follows.
//!
//! ```ignore
//! let settings = SettingsStore::<NotesSettings>::load(Some(user), project);
//! let keymap = KeymapStore::with_default(app_layer, diagnostics, Some(user_keymap), catalog);
//! ConfigService::new()
//!     .settings(settings)
//!     .keymap(keymap)
//!     .start(cx)?
//!     .detach();
//! // Anywhere, then:
//! let font_size = config::settings::<NotesSettings>(cx).font_size;
//! cx.observe_global::<GlobalSettings<NotesSettings>>(|cx| ..).detach();
//! ```
//!
//! Each kind of file is a [`ConfigSource`]: typed settings
//! ([`ConfigService::settings`]) become a [`GlobalSettings`]; a keymap
//! ([`ConfigService::keymap`]) goes to [`keys::set_keymap`], which
//! reinstalls the menus so their shortcuts follow; anything else, such as a
//! theme file, is the app's own source ([`ConfigService::source`],
//! [`ConfigService::on_change`]). Every source's diagnostics are logged
//! when they change, errors at `error` and the rest at `warn`, and the app
//! reads them all with [`diagnostics`]. They and the reloads' `info` lines
//! go under this module's log target, or the app's
//! ([`ConfigService::log_target`]).
//!
//! Every batch of changed files is also published as [`ChangedFiles`],
//! whatever reloading it changed, and the app can have the service watch
//! further files of its own while it needs them ([`watch_files`]).

use std::{
    cell::RefCell,
    collections::VecDeque,
    future::poll_fn,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    task::{Poll, Waker},
};

use gpui::{App, Global, Task};
use kiln_core::{
    ConfigWatcher, Diagnostic, ExtraFiles, KeymapEvent, KeymapLayer, KeymapStore, Os,
    SettingsStore, SettingsType, TreeWatcher,
};

/// The log target the service logs under unless the app names its own:
/// `kiln_platform::config`.
pub const DEFAULT_LOG_TARGET: &str = module_path!();

/// The target the service logs under, as a GPUI global.
struct LogTarget(&'static str);

impl Global for LogTarget {}

/// The log target the config service logs its diagnostics and reloads
/// under: the app's, if it named one ([`ConfigService::log_target`]),
/// once the service has started. A [`ConfigSource`] logging what it
/// reloaded logs under it too.
pub fn log_target(cx: &App) -> &'static str {
    cx.try_global::<LogTarget>()
        .map_or(DEFAULT_LOG_TARGET, |target| target.0)
}

use crate::keys;

/// One kind of config file the service reloads: a settings store, a
/// keymap, a theme. Implement it for a file kiln doesn't know.
pub trait ConfigSource: 'static {
    /// The files it reads, all watched.
    fn paths(&self) -> Vec<PathBuf>;

    /// Directories it reads, each watched recursively: a change anywhere
    /// under one is a batch naming the directory itself.
    fn trees(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// The user's own files among [`ConfigSource::paths`]: the service
    /// creates each one's directory if it's missing, before watching.
    fn user_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Applies what was loaded before the service started: called once,
    /// from [`ConfigService::start`].
    fn install(&mut self, _cx: &mut App) {}

    /// Re-reads whichever of its files are in `changed`, if any, and applies
    /// what changed. A batch may name only other sources' files.
    fn reload(&mut self, changed: &[PathBuf], cx: &mut App);

    /// Called after [`SharedKeymap::update`] swaps the keymap in use, before
    /// the diagnostics are published: for a source whose problems depend on
    /// the keymap (a reload of the keymap's own file calls `reload` instead).
    fn keymap_changed(&mut self, _cx: &mut App) {}

    /// Its files' problems now.
    fn diagnostics(&self) -> Vec<Diagnostic> {
        Vec::new()
    }
}

/// The settings of type `S` in use, as a GPUI global: read them with
/// [`settings`], and follow changes with
/// `cx.observe_global::<GlobalSettings<S>>(..)`, which a reload that
/// changes the settings or their diagnostics notifies.
pub struct GlobalSettings<S> {
    settings: Arc<S>,
    previous: Arc<S>,
    diagnostics: Vec<Diagnostic>,
}

/// The text each settings file's last good table of type `S` came from,
/// the user's first: what the store accepted, not what the files hold now.
/// Apart from [`GlobalSettings`] so that text that changes alone (a
/// comment moving the lines) notifies no one watching the settings.
struct AcceptedSources<S> {
    sources: Vec<String>,
    settings: std::marker::PhantomData<fn() -> S>,
}

impl<S: 'static> Global for AcceptedSources<S> {}

/// The text each settings file of type `S` was accepted from, the user's
/// first: empty with no settings service.
pub fn accepted_sources<S: 'static>(cx: &App) -> Vec<String> {
    (cx.try_global::<AcceptedSources<S>>())
        .map(|accepted| accepted.sources.clone())
        .unwrap_or_default()
}

impl<S: 'static> Global for GlobalSettings<S> {}

impl<S> GlobalSettings<S> {
    /// The settings now.
    pub fn settings(&self) -> &Arc<S> {
        &self.settings
    }

    /// The settings before the last reload, to tell what it changed: the
    /// same as [`GlobalSettings::settings`] before any.
    pub fn previous(&self) -> &Arc<S> {
        &self.previous
    }

    /// The settings files' diagnostics now.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

/// The settings of type `S` in use: `S::default()` if no service holds
/// any.
pub fn settings<S: Default + 'static>(cx: &App) -> Arc<S> {
    cx.try_global::<GlobalSettings<S>>()
        .map(|global| global.settings.clone())
        .unwrap_or_default()
}

/// Every config file's diagnostics, as a GPUI global: observe it to show
/// them as they change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigDiagnostics(pub Vec<Diagnostic>);

impl Global for ConfigDiagnostics {}

/// Every config file's problems now, in the order the service's sources
/// were added.
pub fn diagnostics(cx: &App) -> &[Diagnostic] {
    cx.try_global::<ConfigDiagnostics>()
        .map_or(&[], |diagnostics| &diagnostics.0)
}

/// The files the service's last batch named, as a GPUI global set for
/// every batch once the sources have reloaded, whatever that changed:
/// observe it to follow every change to a file, such as an edit that
/// leaves the settings as they were, which [`GlobalSettings`] doesn't
/// notify. Files are named as the sources and [`watch_files`] name them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChangedFiles(pub Vec<PathBuf>);

impl Global for ChangedFiles {}

/// The files the service's last batch named: see [`ChangedFiles`].
pub fn changed_files(cx: &App) -> &[PathBuf] {
    cx.try_global::<ChangedFiles>()
        .map_or(&[], |changed| &changed.0)
}

/// The files watched for [`watch_files`], as a GPUI global, and the
/// watcher of the service that started last.
#[derive(Default)]
struct ExtraWatches(Rc<RefCell<Extra>>);

impl Global for ExtraWatches {}

#[derive(Default)]
struct Extra {
    next: u64,
    /// Each live [`FileWatch`]'s files, by its id.
    sets: Vec<(u64, Vec<PathBuf>)>,
    watcher: Option<ExtraFiles>,
}

impl Extra {
    /// Every set's files, each once, in order.
    fn files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = Vec::new();
        for file in self.sets.iter().flat_map(|(_, set)| set) {
            if !files.contains(file) {
                files.push(file.clone());
            }
        }
        files
    }

    /// Has the watcher watch every set's files.
    fn sync(&self) {
        if let Some(watcher) = &self.watcher {
            watcher.set(self.files());
        }
    }
}

/// Has the config service's watcher watch `files` too, beside its
/// sources' own, for as long as the returned [`FileWatch`] lives: a file
/// the app reads itself, such as a settings file of a root the sources
/// don't load. A batch naming one goes to every source, which skips the
/// files not its own, and into [`ChangedFiles`]; the first after it's
/// watched names it, as it may have changed since it was read. Called
/// before the service starts, the files are watched once it does. A
/// service with no watcher ([`ConfigService::start_with`]) watches
/// nothing, but [`watched_files`] still lists them.
pub fn watch_files(cx: &mut App, files: Vec<PathBuf>) -> FileWatch {
    let extra = cx.default_global::<ExtraWatches>().0.clone();
    let id = {
        let mut state = extra.borrow_mut();
        let id = state.next;
        state.next += 1;
        state.sets.push((id, files));
        state.sync();
        id
    };
    FileWatch { id, extra }
}

/// Every file [`watch_files`] watches now, each once, in order.
pub fn watched_files(cx: &App) -> Vec<PathBuf> {
    cx.try_global::<ExtraWatches>()
        .map(|extra| extra.0.borrow().files())
        .unwrap_or_default()
}

/// Files the service watches for the app ([`watch_files`]): dropping it
/// stops watching them, unless another names them too.
pub struct FileWatch {
    id: u64,
    extra: Rc<RefCell<Extra>>,
}

impl Drop for FileWatch {
    fn drop(&mut self) {
        let mut extra = self.extra.borrow_mut();
        extra.sets.retain(|(id, _)| *id != self.id);
        extra.sync();
    }
}

/// Logs `diagnostics`: errors at `error`, the rest at `warn`.
pub fn log_diagnostics(diagnostics: &[Diagnostic]) {
    log_diagnostics_as(DEFAULT_LOG_TARGET, diagnostics);
}

/// Logs `diagnostics` as [`log_diagnostics`] does, under `target`.
pub fn log_diagnostics_as(target: &str, diagnostics: &[Diagnostic]) {
    for diagnostic in diagnostics {
        if diagnostic.is_error() {
            log::error!(target: target, "{diagnostic}");
        } else {
            log::warn!(target: target, "{diagnostic}");
        }
    }
}

/// Watches config files and applies their changes; see the module docs.
#[derive(Default)]
pub struct ConfigService {
    sources: Vec<Box<dyn ConfigSource>>,
    dirs: Vec<PathBuf>,
    log_target: Option<&'static str>,
    keymap: Option<SharedKeymap>,
}

type Sources = RefCell<Vec<Box<dyn ConfigSource>>>;

/// The sources of the service that started last, kept once its task ends
/// (its batches closed, or nothing to watch): for [`SharedKeymap::update`]
/// to publish every source's diagnostics.
struct Running(Rc<Sources>);

impl Global for Running {}

/// Set when [`SharedKeymap::update`] swaps the keymap while the sources
/// are borrowed (a batch applying): the batch tells them once it's done.
struct KeymapPending;

impl Global for KeymapPending {}

/// The keymap store a [`ConfigService`] reloads, shared so the app can
/// reach it after the service starts ([`ConfigService::keymap_store`]):
/// to lay new default layers under the user's file, say, as commands are
/// registered.
#[derive(Clone)]
pub struct SharedKeymap {
    store: Rc<RefCell<KeymapStore>>,
    /// The default layers as read on each platform, as
    /// [`SharedKeymap::set_platform_defaults`] last gave them, or as
    /// [`SharedKeymap::set_platform_resolver`]'s resolver has read them
    /// so far.
    platforms: Rc<RefCell<Option<PlatformDefaults>>>,
}

/// What reads a platform's default layers when they're first asked for
/// ([`SharedKeymap::set_platform_resolver`]): those the store's would be
/// on that platform.
pub type PlatformResolver = Rc<dyn Fn(Os, &App) -> Vec<KeymapLayer>>;

/// Every platform's default layers read so far, and the platform the
/// store's are read on.
struct PlatformDefaults {
    here: Os,
    /// In [`Os::ALL`]'s order, `here`'s among them.
    layers: Vec<(Os, Vec<KeymapLayer>)>,
    /// Reads the platforms not in `layers` yet, if they weren't all given.
    resolve: Option<PlatformResolver>,
}

/// Puts `layers` in [`Os::ALL`]'s order.
fn sort_by_os(layers: &mut [(Os, Vec<KeymapLayer>)]) {
    layers.sort_by_key(|(os, _)| Os::ALL.iter().position(|each| each == os));
}

impl SharedKeymap {
    fn new(store: KeymapStore) -> Self {
        Self {
            store: Rc::new(RefCell::new(store)),
            platforms: Rc::default(),
        }
    }

    /// The store's effective keymap now.
    pub fn keymap(&self) -> Arc<kiln_core::Keymap> {
        self.store.borrow().keymap().clone()
    }

    /// The store's default layers now, which the user's file lies over:
    /// for an app that edits that file to read it on them.
    pub fn defaults(&self) -> Vec<KeymapLayer> {
        self.store.borrow().defaults().to_vec()
    }

    /// The default layers as read on every platform, in [`Os::ALL`]'s
    /// order, each list as [`SharedKeymap::defaults`] would be there: for
    /// an app that edits the user's file to tell what an entry for
    /// another platform does to them. `None` unless they were given
    /// ([`SharedKeymap::set_platform_defaults`],
    /// [`SharedKeymap::set_platform_resolver`]) with the store's defaults
    /// as they are now: given before a change to them, they're stale.
    ///
    /// A platform's that were left to a resolver are read now, the first
    /// time they're asked for, and kept as long as the defaults are.
    pub fn platform_defaults(&self, cx: &App) -> Option<Vec<(Os, Vec<KeymapLayer>)>> {
        let resolve = {
            let platforms = self.platforms.borrow();
            let platforms = platforms.as_ref()?;
            let store = self.store.borrow();
            let (_, here) = (platforms.layers.iter()).find(|(os, _)| *os == platforms.here)?;
            if here.as_slice() != store.defaults() {
                return None;
            }
            if platforms.layers.len() == Os::ALL.len() {
                return Some(platforms.layers.clone());
            }
            platforms.resolve.clone()?
        };
        // Neither borrowed while the resolver runs, which may reach the
        // store; nor a platform read twice, should it give them meanwhile.
        for os in Os::ALL {
            let held = self.held_platforms().contains(&os);
            if held {
                continue;
            }
            let layers = resolve(os, cx);
            let mut platforms = self.platforms.borrow_mut();
            let platforms = platforms.as_mut()?;
            if !platforms.layers.iter().any(|(each, _)| *each == os) {
                platforms.layers.push((os, layers));
                sort_by_os(&mut platforms.layers);
            }
        }
        // As read: unless they went stale meanwhile, as above.
        self.platform_defaults(cx)
    }

    /// The platforms whose default layers are held now, given or read
    /// ([`SharedKeymap::platform_defaults`]), in [`Os::ALL`]'s order,
    /// stale or not: for a test to tell that those left to a resolver
    /// aren't read before they're asked for.
    pub fn held_platforms(&self) -> Vec<Os> {
        let platforms = self.platforms.borrow();
        let layers = platforms
            .as_ref()
            .map(|platforms| platforms.layers.as_slice());
        (layers.unwrap_or_default().iter())
            .map(|(os, _)| *os)
            .collect()
    }

    /// Keeps `layers`, the default layers as read on each platform, the
    /// store's own as read on `here` among them, for
    /// [`SharedKeymap::platform_defaults`]. The store is left as it is.
    pub fn set_platform_defaults(&self, here: Os, mut layers: Vec<(Os, Vec<KeymapLayer>)>) {
        sort_by_os(&mut layers);
        *self.platforms.borrow_mut() = Some(PlatformDefaults {
            here,
            layers,
            resolve: None,
        });
    }

    /// Keeps the store's default layers as they are now as `here`'s, and
    /// `resolve` to read every other platform's when
    /// [`SharedKeymap::platform_defaults`] first asks for them, rather
    /// than now: an app's keymap read again for each platform it isn't
    /// running on, which only an edit of the user's file needs. The store
    /// is left as it is.
    pub fn set_platform_resolver(&self, here: Os, resolve: PlatformResolver) {
        let layers = vec![(here, self.defaults())];
        *self.platforms.borrow_mut() = Some(PlatformDefaults {
            here,
            layers,
            resolve: Some(resolve),
        });
    }

    /// The store's diagnostics now.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.store.borrow().diagnostics().to_vec()
    }

    /// Changes the store with `change`, such as
    /// [`KeymapStore::set_defaults`], and applies what it says changed as
    /// a reload of the user's file does: a new keymap goes to
    /// [`keys::init`] (which swaps it, reinstalling the menus), and new
    /// diagnostics are logged and published in [`ConfigDiagnostics`]. The
    /// service's `reloaded` hook isn't called: that's for the user's file.
    pub fn update(
        &self,
        cx: &mut App,
        change: impl FnOnce(&mut KeymapStore) -> Option<KeymapEvent>,
    ) {
        let (event, previous) = {
            let mut store = self.store.borrow_mut();
            let previous = store.diagnostics().to_vec();
            (change(&mut store), previous)
        };
        let Some(event) = event else {
            return;
        };
        let swapped = event.keymap != event.previous;
        let running = cx.try_global::<Running>().map(|running| running.0.clone());
        if swapped {
            keys::init(cx, event.keymap);
            // Borrowed only while a batch applies, which publishes once
            // it's done.
            match running.as_ref().map(|sources| sources.try_borrow_mut()) {
                Some(Ok(mut sources)) => {
                    for source in sources.iter_mut() {
                        source.keymap_changed(cx);
                    }
                }
                Some(Err(_)) => cx.set_global(KeymapPending),
                None => {}
            }
        }
        let changed = event.diagnostics != previous;
        if changed {
            log_diagnostics_as(log_target(cx), &event.diagnostics);
        }
        if (changed || swapped)
            && let Some(sources) = running
            && let Ok(sources) = sources.try_borrow()
        {
            publish(&sources, cx);
        }
    }
}

impl ConfigService {
    pub fn new() -> Self {
        Self::default()
    }

    /// Typed settings: [`GlobalSettings<S>`] holds them from
    /// [`ConfigService::start`] on, and is set again on each reload that
    /// changes them or their diagnostics. A change to the settings
    /// redraws every window.
    pub fn settings<S: SettingsType>(self, store: SettingsStore<S>) -> Self {
        self.source(SettingsSource { store })
    }

    /// The keymap: installed with [`keys::init`] on start, then each
    /// reload that changes it goes to [`keys::set_keymap`], which also
    /// reinstalls the menus with their new shortcuts.
    pub fn keymap(self, store: KeymapStore) -> Self {
        self.keymap_with(store, |_| {})
    }

    /// [`ConfigService::keymap`], calling `reloaded` after each reload
    /// that swaps the keymap, once it's in use: to report on the new
    /// keymap, say.
    pub fn keymap_with(
        mut self,
        store: KeymapStore,
        reloaded: impl FnMut(&mut App) + 'static,
    ) -> Self {
        let store = SharedKeymap::new(store);
        self.keymap = Some(store.clone());
        self.source(KeymapSource {
            store,
            reloaded: Box::new(reloaded),
        })
    }

    /// The keymap store, shared with the service, so the app can change
    /// it once the service has started: the last one given to
    /// [`ConfigService::keymap`] or [`ConfigService::keymap_with`], if any.
    pub fn keymap_store(&self) -> Option<SharedKeymap> {
        self.keymap.clone()
    }

    /// Logs diagnostics and reloads under `target`, such as the app's
    /// crate name, instead of this module's, so the app's logger treats
    /// them as its own: see [`log_target`].
    pub fn log_target(mut self, target: &'static str) -> Self {
        self.log_target = Some(target);
        self
    }

    /// Any other kind of file.
    pub fn source(mut self, source: impl ConfigSource) -> Self {
        self.sources.push(Box::new(source));
        self
    }

    /// Calls `reload` with every batch naming any of `paths`, with the
    /// batch: for an app that reloads its files itself.
    pub fn on_change(
        self,
        paths: Vec<PathBuf>,
        reload: impl FnMut(&[PathBuf], &mut App) + 'static,
    ) -> Self {
        self.source(OnChange { paths, reload })
    }

    /// Creates `dir` if it's missing when the service starts. The watcher
    /// takes a missing directory up only when its periodic re-stat sees it
    /// created, so a file the app creates in it at once, as a Settings
    /// command does, would apply only seconds later.
    pub fn create_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dirs.push(dir.into());
        self
    }

    /// Every source's files, each once, in order.
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = Vec::new();
        for path in self.sources.iter().flat_map(|source| source.paths()) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        paths
    }

    /// Every source's directories watched recursively
    /// ([`ConfigSource::trees`]), each once, in order.
    pub fn trees(&self) -> Vec<PathBuf> {
        let mut trees: Vec<PathBuf> = Vec::new();
        for tree in self.sources.iter().flat_map(|source| source.trees()) {
            if !trees.contains(&tree) {
                trees.push(tree);
            }
        }
        trees
    }

    /// Applies what each source loaded, then watches their files,
    /// reloading on the main thread for as long as the task runs: detach
    /// it, or hold it. Each user file's directory is created first if it's
    /// missing, as are those from [`ConfigService::create_dir`]. The
    /// watcher's first batch names every file, so a save made between
    /// loading and watching applies too. The sources' directories
    /// ([`ConfigSource::trees`]) are watched by a [`TreeWatcher`] into the
    /// same batches, its first naming each that exists.
    ///
    /// The watcher also watches the files the app asks for
    /// ([`watch_files`]).
    ///
    /// If the files can't be watched, what was loaded still applies, and
    /// the error says why they won't reload.
    pub fn start(mut self, cx: &mut App) -> io::Result<Task<()>> {
        self.create_dirs();
        let (sender, batches) = batch_channel();
        let paths = self.paths();
        let trees = self.trees();
        self.install(cx);
        let tree_watcher = if trees.is_empty() {
            None
        } else {
            let sender = sender.clone();
            let watcher = TreeWatcher::new(trees, move |batch| sender.send(batch));
            Some(watcher.map_err(io::Error::other)?)
        };
        let watcher =
            ConfigWatcher::new(paths, move |batch| sender.send(batch)).map_err(io::Error::other)?;
        Ok(self.run(batches, Some(Watchers(watcher, tree_watcher)), cx))
    }

    /// [`ConfigService::start`] without a watcher: `batches` says which
    /// files changed, as the watcher would, and names a source's
    /// directory ([`ConfigSource::trees`]) for a change under it.
    /// Directories are created as
    /// `start` creates them. For tests, and for an app with
    /// its own watcher.
    pub fn start_with(mut self, batches: Batches, cx: &mut App) -> Task<()> {
        self.create_dirs();
        self.install(cx);
        self.run(batches, None, cx)
    }

    /// Creates each user file's directory, and those from
    /// [`ConfigService::create_dir`], if missing.
    fn create_dirs(&mut self) {
        let dirs = self.sources.iter().flat_map(|source| {
            source
                .user_files()
                .into_iter()
                .filter_map(|file| file.parent().map(Path::to_owned))
        });
        let dirs: Vec<PathBuf> = dirs.chain(self.dirs.drain(..)).collect();
        for dir in dirs {
            if !dir.as_os_str().is_empty()
                && let Err(error) = std::fs::create_dir_all(&dir)
            {
                log::warn!("can't create {}: {error}", dir.display());
            }
        }
    }

    fn install(&mut self, cx: &mut App) {
        if let Some(target) = self.log_target {
            cx.set_global(LogTarget(target));
        }
        for source in &mut self.sources {
            source.install(cx);
        }
        let all = self.sources.iter().flat_map(|source| source.diagnostics());
        cx.set_global(ConfigDiagnostics(all.collect()));
    }

    fn run(self, mut batches: Batches, watcher: Option<Watchers>, cx: &mut App) -> Task<()> {
        let sources = Rc::new(RefCell::new(self.sources));
        cx.set_global(Running(sources.clone()));
        {
            let extra = cx.default_global::<ExtraWatches>().0.clone();
            let mut extra = extra.borrow_mut();
            extra.watcher = (watcher.as_ref()).map(|watchers| watchers.0.extra_files());
            extra.sync();
        }
        cx.spawn(async move |cx| {
            // Watching for as long as this task runs.
            let _watcher = watcher;
            while let Some(batch) = batches.next().await {
                cx.update(|cx| apply(&sources, &batch, cx));
            }
        })
    }
}

/// What [`ConfigService::start`] watches with, held by its task.
struct Watchers(
    ConfigWatcher,
    #[allow(dead_code, reason = "held, not read")] Option<TreeWatcher>,
);

/// Hands `batch` to every source, logging diagnostics that changed, then
/// publishing them all if they did, and the batch as [`ChangedFiles`].
fn apply(sources: &Sources, batch: &[PathBuf], cx: &mut App) {
    let mut sources = sources.borrow_mut();
    for source in sources.iter_mut() {
        let previous = source.diagnostics();
        source.reload(batch, cx);
        let diagnostics = source.diagnostics();
        if diagnostics != previous {
            log_diagnostics_as(log_target(cx), &diagnostics);
        }
    }
    // A source swapped the keymap while this batch had the sources
    // borrowed: the ones before it have found their problems against the
    // old one.
    if cx.has_global::<KeymapPending>() {
        cx.remove_global::<KeymapPending>();
        for source in sources.iter_mut() {
            source.keymap_changed(cx);
        }
    }
    publish(&sources, cx);
    cx.set_global(ChangedFiles(batch.to_vec()));
}

/// Sets [`ConfigDiagnostics`] to every source's diagnostics, if they
/// differ from it.
fn publish(sources: &[Box<dyn ConfigSource>], cx: &mut App) {
    let all = ConfigDiagnostics(
        sources
            .iter()
            .flat_map(|source| source.diagnostics())
            .collect(),
    );
    if cx.try_global::<ConfigDiagnostics>() != Some(&all) {
        cx.set_global(all);
    }
}

fn accepted<S: SettingsType>(store: &SettingsStore<S>) -> Vec<String> {
    (store.accepted_sources().into_iter())
        .map(str::to_owned)
        .collect()
}

struct SettingsSource<S> {
    store: SettingsStore<S>,
}

impl<S: SettingsType> SettingsSource<S> {
    fn keep_sources(&self, cx: &mut App) {
        let sources = accepted(&self.store);
        if accepted_sources::<S>(cx) != sources {
            cx.set_global(AcceptedSources::<S> {
                sources,
                settings: std::marker::PhantomData,
            });
        }
    }
}

impl<S: SettingsType> ConfigSource for SettingsSource<S> {
    fn paths(&self) -> Vec<PathBuf> {
        self.store.paths()
    }

    fn user_files(&self) -> Vec<PathBuf> {
        self.store
            .user_path()
            .map(Path::to_owned)
            .into_iter()
            .collect()
    }

    fn install(&mut self, cx: &mut App) {
        let settings = self.store.settings().clone();
        cx.set_global(GlobalSettings {
            previous: settings.clone(),
            settings,
            diagnostics: self.store.diagnostics().to_vec(),
        });
        cx.set_global(AcceptedSources::<S> {
            sources: accepted(&self.store),
            settings: std::marker::PhantomData,
        });
    }

    fn reload(&mut self, changed: &[PathBuf], cx: &mut App) {
        let Some(event) = self.store.reload(changed) else {
            // The text may have changed with nothing else: a comment moves
            // the lines other sources place their problems at.
            self.keep_sources(cx);
            return;
        };
        let refresh = event.settings != event.previous;
        if refresh {
            log::info!(target: log_target(cx), "settings reloaded");
        }
        cx.set_global(GlobalSettings {
            settings: event.settings,
            previous: event.previous,
            diagnostics: event.diagnostics,
        });
        self.keep_sources(cx);
        if refresh {
            cx.refresh_windows();
        }
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.store.diagnostics().to_vec()
    }
}

/// The keymap store of the service that started last.
struct InstalledKeymap(SharedKeymap);

impl Global for InstalledKeymap {}

/// The keymap store of the config service that started last, if it had
/// one ([`ConfigService::keymap`]): what the keymap in use is built from.
pub fn keymap_store(cx: &App) -> Option<SharedKeymap> {
    cx.try_global::<InstalledKeymap>()
        .map(|installed| installed.0.clone())
}

struct KeymapSource {
    store: SharedKeymap,
    reloaded: Box<dyn FnMut(&mut App)>,
}

impl ConfigSource for KeymapSource {
    fn paths(&self) -> Vec<PathBuf> {
        self.store.store.borrow().paths()
    }

    fn user_files(&self) -> Vec<PathBuf> {
        self.paths()
    }

    fn install(&mut self, cx: &mut App) {
        cx.set_global(InstalledKeymap(self.store.clone()));
        keys::init(cx, self.store.keymap());
    }

    fn reload(&mut self, changed: &[PathBuf], cx: &mut App) {
        // Not borrowed while the hook runs, which may change it.
        let event = self.store.store.borrow_mut().reload(changed);
        let Some(event) = event else {
            return;
        };
        if event.keymap != event.previous {
            log::info!(target: log_target(cx), "keymap reloaded");
            keys::set_keymap(cx, event.keymap);
            (self.reloaded)(cx);
        }
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.store.diagnostics()
    }
}

struct OnChange<F> {
    paths: Vec<PathBuf>,
    reload: F,
}

impl<F: FnMut(&[PathBuf], &mut App) + 'static> ConfigSource for OnChange<F> {
    fn paths(&self) -> Vec<PathBuf> {
        self.paths.clone()
    }

    fn reload(&mut self, changed: &[PathBuf], cx: &mut App) {
        if changed.iter().any(|path| self.paths.contains(path)) {
            (self.reload)(changed, cx);
        }
    }
}

/// A queue of batches of changed files, from a [`BatchSender`] on any
/// thread to the service on the main thread. kiln's own, so kiln needs no
/// channel crate.
struct Queue {
    batches: VecDeque<Vec<PathBuf>>,
    waker: Option<Waker>,
    senders: usize,
}

type Shared = Arc<Mutex<Queue>>;

fn lock(queue: &Shared) -> std::sync::MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A channel of batches of changed files, for
/// [`ConfigService::start_with`].
pub fn batch_channel() -> (BatchSender, Batches) {
    let queue = Arc::new(Mutex::new(Queue {
        batches: VecDeque::new(),
        waker: None,
        senders: 1,
    }));
    (BatchSender(queue.clone()), Batches(queue))
}

/// Sends batches of changed files, from any thread. Once every sender is
/// dropped, the service stops.
pub struct BatchSender(Shared);

impl BatchSender {
    /// Queues `batch`: the files that changed, as [`ConfigWatcher`] names
    /// them.
    pub fn send(&self, batch: Vec<PathBuf>) {
        let waker = {
            let mut queue = lock(&self.0);
            queue.batches.push_back(batch);
            queue.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl Clone for BatchSender {
    fn clone(&self) -> Self {
        lock(&self.0).senders += 1;
        Self(self.0.clone())
    }
}

impl Drop for BatchSender {
    fn drop(&mut self) {
        let waker = {
            let mut queue = lock(&self.0);
            queue.senders -= 1;
            if queue.senders == 0 {
                queue.waker.take()
            } else {
                None
            }
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// The receiving end of [`batch_channel`].
pub struct Batches(Shared);

impl Batches {
    /// The next batch, or `None` once the queue is empty and every sender
    /// is dropped.
    pub async fn next(&mut self) -> Option<Vec<PathBuf>> {
        poll_fn(|context| {
            let mut queue = lock(&self.0);
            if let Some(batch) = queue.batches.pop_front() {
                Poll::Ready(Some(batch))
            } else if queue.senders == 0 {
                Poll::Ready(None)
            } else {
                queue.waker = Some(context.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

impl Drop for Batches {
    /// Drops the waker here, on the thread that took it: a sender on the
    /// watcher's thread then has nothing to wake.
    fn drop(&mut self) {
        let waker = lock(&self.0).waker.take();
        drop(waker);
    }
}
