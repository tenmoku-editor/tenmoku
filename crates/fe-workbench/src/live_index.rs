//! [`LiveIndex`]: a project index the workbench builds in the background
//! the first time something asks for it, and keeps current from the
//! project panel's watcher batches. Navigation's [`fe_nav::SymbolIndex`]
//! and Ask's [`fe_nav::CodeIndex`] both go through it ([`Incremental`]).
//!
//! The build walks the root on the background executor, extending the
//! index under its write lock a batch at a time and reporting progress.
//! Watcher batches are dropped before the index exists, as the build will
//! see the disk as it is; held while it builds; then planned under the lock
//! and extracted outside it, one batch at a time, in order. A new root, or
//! dropping it, cancels the build and the reindexing.

use std::{
    mem,
    path::{Path, PathBuf},
    sync::{
        Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::{AtomicBool, Ordering},
    },
};

use async_channel::{Receiver, Sender};
use fe_nav::{
    BuildOptions, CodeIndex, Extracted, ExtractedChunks, FileChunks, FileSymbols, MAX_BATCH_FILES,
    Reindex, SymbolIndex,
};
use fe_project::FsChange;
use gpui::{AppContext as _, Context, Task};

use crate::Workbench;

/// An index built from a root by [`fe_nav`]'s pipeline and kept current
/// from watcher batches: [`SymbolIndex`] and [`CodeIndex`].
pub(crate) trait Incremental: Send + Sync + 'static {
    /// What a build hands its sink.
    type Batch: Send;
    /// What [`Incremental::extract_all`] reads.
    type Extracted: Send;

    /// An empty index of `root`, resolving it on disk.
    fn new(root: PathBuf) -> Self;

    /// Walks `root` and extracts its files, handing batches to `sink`.
    fn build(
        root: &Path,
        options: &BuildOptions,
        cancel: Arc<AtomicBool>,
        sink: impl FnMut(Self::Batch),
    );

    fn extend(&mut self, batch: Self::Batch);

    fn finish(&mut self) -> Reindex;

    fn plan(&mut self, changes: &[FsChange]) -> Reindex;

    fn canonical_root(&self) -> &Path;

    /// Extracts `paths` from `root`, the index's canonical one.
    fn extract_all(
        root: &Path,
        paths: &[PathBuf],
        threads: usize,
        cancel: &AtomicBool,
    ) -> Self::Extracted;

    fn update(&mut self, extracted: Self::Extracted);

    /// How many files are indexed, and whether the build is complete.
    fn progress(&self) -> (usize, bool);
}

impl Incremental for SymbolIndex {
    type Batch = Vec<FileSymbols>;
    type Extracted = Extracted;

    fn new(root: PathBuf) -> Self {
        SymbolIndex::new(root)
    }

    fn build(
        root: &Path,
        options: &BuildOptions,
        cancel: Arc<AtomicBool>,
        sink: impl FnMut(Self::Batch),
    ) {
        fe_nav::build(root, options, cancel, sink);
    }

    fn extend(&mut self, batch: Self::Batch) {
        SymbolIndex::extend(self, batch);
    }

    fn finish(&mut self) -> Reindex {
        SymbolIndex::finish(self)
    }

    fn plan(&mut self, changes: &[FsChange]) -> Reindex {
        SymbolIndex::plan(self, changes)
    }

    fn canonical_root(&self) -> &Path {
        SymbolIndex::canonical_root(self)
    }

    fn extract_all(
        root: &Path,
        paths: &[PathBuf],
        threads: usize,
        cancel: &AtomicBool,
    ) -> Self::Extracted {
        fe_nav::extract_all(root, paths, threads, cancel)
    }

    fn update(&mut self, extracted: Self::Extracted) {
        SymbolIndex::update(self, extracted);
    }

    fn progress(&self) -> (usize, bool) {
        SymbolIndex::progress(self)
    }
}

impl Incremental for CodeIndex {
    type Batch = Vec<FileChunks>;
    type Extracted = ExtractedChunks;

    fn new(root: PathBuf) -> Self {
        CodeIndex::new(root)
    }

    fn build(
        root: &Path,
        options: &BuildOptions,
        cancel: Arc<AtomicBool>,
        sink: impl FnMut(Self::Batch),
    ) {
        fe_nav::build_chunks(root, options, cancel, sink);
    }

    fn extend(&mut self, batch: Self::Batch) {
        CodeIndex::extend(self, batch);
    }

    fn finish(&mut self) -> Reindex {
        CodeIndex::finish(self)
    }

    fn plan(&mut self, changes: &[FsChange]) -> Reindex {
        CodeIndex::plan(self, changes)
    }

    fn canonical_root(&self) -> &Path {
        CodeIndex::canonical_root(self)
    }

    fn extract_all(
        root: &Path,
        paths: &[PathBuf],
        threads: usize,
        cancel: &AtomicBool,
    ) -> Self::Extracted {
        fe_nav::extract_all_chunks(root, paths, threads, cancel)
    }

    fn update(&mut self, extracted: Self::Extracted) {
        CodeIndex::update(self, extracted);
    }

    fn progress(&self) -> (usize, bool) {
        CodeIndex::progress(self)
    }
}

/// Finds a [`LiveIndex`] on the workbench, for its tasks to come back to.
pub(crate) type Access<I> = fn(&mut Workbench) -> &mut LiveIndex<I>;

/// Told once the index exists, before [`LiveIndex::start`]'s receiver
/// closes: the root and the index.
pub(crate) type OnCreated<I> = fn(&mut Workbench, &Path, &Arc<RwLock<I>>, &mut Context<Workbench>);

/// Told how many files are indexed while the build runs, and `None` once
/// it's done and after each watcher batch is applied.
pub(crate) type OnProgress = fn(&mut Workbench, Option<usize>, &mut Context<Workbench>);

enum Build {
    /// Nothing has asked for the index with this root yet. Dropping the
    /// sender closes [`LiveIndex::ready`].
    NotStarted(Sender<()>),
    Running {
        _build: Task<()>,
    },
    Done,
}

/// One index of the workbench's root, built on first use and kept current.
pub(crate) struct LiveIndex<I: Incremental> {
    root: Option<PathBuf>,
    access: Access<I>,
    on_created: Option<OnCreated<I>>,
    on_progress: Option<OnProgress>,
    /// Closed once the index for `root` exists.
    ready: Receiver<()>,
    build: Build,
    /// Set once the build has created it.
    index: Option<Arc<RwLock<I>>>,
    /// Stops the build and the reindexing when the root goes.
    cancel: Arc<AtomicBool>,
    /// Watcher batches to apply: held while the build runs, then applied
    /// one batch at a time, in order.
    held: Vec<FsChange>,
    applying: Option<Task<()>>,
    /// Builds started.
    #[cfg(test)]
    pub(crate) builds: usize,
    /// Awaited before the next build walks.
    #[cfg(test)]
    pub(crate) build_gate: Option<Receiver<()>>,
}

impl<I: Incremental> LiveIndex<I> {
    /// An index of `root`, built on the first [`LiveIndex::start`]; `access`
    /// finds it on the workbench.
    pub(crate) fn new(root: Option<PathBuf>, access: Access<I>) -> Self {
        let (ready_tx, ready) = async_channel::bounded(1);
        Self {
            root,
            access,
            on_created: None,
            on_progress: None,
            ready,
            build: Build::NotStarted(ready_tx),
            index: None,
            cancel: Arc::default(),
            held: Vec::new(),
            applying: None,
            #[cfg(test)]
            builds: 0,
            #[cfg(test)]
            build_gate: None,
        }
    }

    /// Calls `on_created` once each build has made the index, before
    /// [`LiveIndex::start`]'s receiver closes.
    pub(crate) fn on_created(mut self, on_created: OnCreated<I>) -> Self {
        self.on_created = Some(on_created);
        self
    }

    /// Calls `on_progress` as the build goes and as batches apply.
    pub(crate) fn on_progress(mut self, on_progress: OnProgress) -> Self {
        self.on_progress = Some(on_progress);
        self
    }

    pub(crate) fn root(&self) -> Option<&PathBuf> {
        self.root.as_ref()
    }

    /// The index, once the build has made it.
    pub(crate) fn index(&self) -> Option<&Arc<RwLock<I>>> {
        self.index.as_ref()
    }

    /// Whether a build has started with this root.
    pub(crate) fn started(&self) -> bool {
        !matches!(self.build, Build::NotStarted(_))
    }

    /// The index's files and whether it's complete, once it exists.
    #[cfg_attr(not(test), allow(dead_code, reason = "tests read it"))]
    pub(crate) fn progress(&self) -> Option<(usize, bool)> {
        self.index.as_ref().map(|index| read(index).progress())
    }

    /// The watcher changes held, waiting to be applied.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.held.len()
    }

    /// Indexes `root` from now on, or nothing: the old root's build and
    /// reindexing stop and its index goes, a new one being built on the next
    /// [`LiveIndex::start`] if there's a root.
    pub(crate) fn set_root(&mut self, root: Option<PathBuf>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        let (ready_tx, ready) = async_channel::bounded(1);
        self.ready = ready;
        self.build = Build::NotStarted(ready_tx);
        self.index = None;
        self.held.clear();
        self.applying = None;
        self.root = root;
    }

    /// Starts building the index the first time, and gives what closes once
    /// it exists; `None` without a root.
    pub(crate) fn start(&mut self, cx: &mut Context<Workbench>) -> Option<Receiver<()>> {
        let root = self.root.clone()?;
        if let Build::NotStarted(_) = self.build {
            let Build::NotStarted(ready) = mem::replace(&mut self.build, Build::Done) else {
                unreachable!("matched above")
            };
            self.build = Build::Running {
                _build: self.spawn_build(root, ready, cx),
            };
        }
        Some(self.ready.clone())
    }

    fn spawn_build(
        &mut self,
        root: PathBuf,
        ready: Sender<()>,
        cx: &mut Context<Workbench>,
    ) -> Task<()> {
        #[cfg(test)]
        let gate = {
            self.builds += 1;
            self.build_gate.take()
        };
        let access = self.access;
        let cancel = self.cancel.clone();
        cx.spawn(async move |workbench, cx| {
            // `I::new` resolves the root on disk.
            let index = cx
                .background_spawn({
                    let root = root.clone();
                    async move { Arc::new(RwLock::new(I::new(root))) }
                })
                .await;
            let stored = workbench.update(cx, |workbench, cx| {
                let live = access(workbench);
                live.index = Some(index.clone());
                if let Some(on_created) = live.on_created {
                    on_created(workbench, &root, &index, cx);
                }
            });
            drop(ready);
            if stored.is_err() {
                return;
            }
            #[cfg(test)]
            if let Some(gate) = gate {
                gate.recv().await.ok();
            }
            let (sender, batches) = async_channel::unbounded();
            let build = cx.background_spawn(async move {
                I::build(&root, &BuildOptions::default(), cancel.clone(), |batch| {
                    let mut index = write(&index);
                    index.extend(batch);
                    sender.send_blocking(index.progress().0).ok();
                });
                let reindex = write(&index).finish();
                reextract(&index, &reindex.extract, &cancel);
            });
            // The channel closes once the build is done.
            while let Ok(indexed) = batches.recv().await {
                let updated = workbench.update(cx, |workbench, cx| {
                    if let Some(on_progress) = access(workbench).on_progress {
                        on_progress(workbench, Some(indexed), cx);
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
            build.await;
            workbench
                .update(cx, |workbench, cx| {
                    let live = access(workbench);
                    live.build = Build::Done;
                    live.apply_held(cx);
                    if let Some(on_progress) = live.on_progress {
                        on_progress(workbench, None, cx);
                    }
                })
                .ok();
        })
    }

    /// A watcher batch, as the project panel got it: held while the index
    /// builds. Before the index exists it's dropped, since the build will
    /// see the disk as it is.
    pub(crate) fn fs_changed(&mut self, changes: &[FsChange], cx: &mut Context<Workbench>) {
        if self.index.is_none() {
            return;
        }
        self.held.extend_from_slice(changes);
        if let Build::Done = self.build {
            self.apply_held(cx);
        }
    }

    /// Plans the held batches in the background, then extracts the files
    /// the plan names without the lock and updates the index with them,
    /// unless an apply is running: they wait for it, so they apply in order.
    fn apply_held(&mut self, cx: &mut Context<Workbench>) {
        if self.applying.is_some() || self.held.is_empty() {
            return;
        }
        let Some(index) = self.index.clone() else {
            return self.held.clear();
        };
        let changes = mem::take(&mut self.held);
        let cancel = self.cancel.clone();
        let access = self.access;
        let apply = cx.background_spawn(async move {
            let reindex = write(&index).plan(&changes);
            reextract(&index, &reindex.extract, &cancel);
        });
        self.applying = Some(cx.spawn(async move |workbench, cx| {
            apply.await;
            workbench
                .update(cx, |workbench, cx| {
                    let live = access(workbench);
                    live.applying = None;
                    live.apply_held(cx);
                    if let Some(on_progress) = live.on_progress {
                        on_progress(workbench, None, cx);
                    }
                })
                .ok();
        }));
    }
}

impl<I: Incremental> Drop for LiveIndex<I> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Extracts `paths` from the index's root, without its lock, and updates
/// the index with them, a chunk at a time.
fn reextract<I: Incremental>(index: &RwLock<I>, paths: &[PathBuf], cancel: &AtomicBool) {
    if paths.is_empty() {
        return;
    }
    let root = read(index).canonical_root().to_owned();
    for chunk in paths.chunks(MAX_BATCH_FILES) {
        let extracted = I::extract_all(&root, chunk, 0, cancel);
        write(index).update(extracted);
    }
}

/// The index, read, even if a writer panicked.
pub(crate) fn read<I>(index: &RwLock<I>) -> RwLockReadGuard<'_, I> {
    index.read().unwrap_or_else(PoisonError::into_inner)
}

fn write<I>(index: &RwLock<I>) -> RwLockWriteGuard<'_, I> {
    index.write().unwrap_or_else(PoisonError::into_inner)
}
