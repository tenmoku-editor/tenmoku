//! Open files kept in step with disk, a diff view's working side among
//! them (`git_diff`'s [`Workbench::file_editors`]), and the buffers a lane
//! holds with no editor (`lane_buffers.rs`), always clean: a watcher batch
//! naming an open editor's or a lane buffer's file, a rescan, or the window
//! becoming active checks them. A file changed on disk reloads into a
//! clean buffer, and asks first (Reload or Keep Mine) over unsaved changes, one prompt at a
//! time. Stats and reads run on the background executor.
//!
//! A buffer is checked once however many panes or splits show it, and not
//! while a save of it runs: then once the save is over, so a save's own
//! write is never taken for someone else's. Each step of a check holds to
//! the buffer's stamp as the check started: if a save or a reload moved it
//! meanwhile, what the step found is stale, and the check starts over.
//!
//! Files are stat'd, read and resolved through the window's
//! [`FsHost`], so a remote window's follow its host's disk.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use fe_buffer::{Buffer, BufferId, DecodedFile, DiskStamp, Text, local_history::Reason};
use fe_gpui::{EditorView, pane_item::file_name};
use fe_host::{FsHost, LocalFs};
use fe_project::FsChange;
use gpui::{AppContext as _, Context, Entity, EntityId, PromptLevel, Subscription, Window};
use kiln_l10n::tr;

use crate::Workbench;

/// The answers to the prompt over a dirty buffer whose file changed, by
/// its buttons' order: Reload, Keep Mine. A prompt dismissed without either
/// (another prompt replaced it) changes nothing.
const RELOAD: usize = 0;
const KEEP_MINE: usize = 1;

/// A batch naming more paths than this checks every open buffer, as a
/// rescan does: a stat per buffer is cheaper than resolving every path.
const MAX_BATCH_PATHS: usize = 512;

/// How often buffers waiting for their save look again, in case no editor
/// of theirs is notified as it ends (the one saving closed).
const SAVE_POLL: Duration = Duration::from_millis(250);

/// The workbench's part: what's being checked, and what waits.
pub(crate) struct DiskSync {
    /// Per editor checked: its path, and the canonical path that resolves
    /// to, as first checked. A lane buffer's key is canonical already.
    canonical: HashMap<Watched, (PathBuf, PathBuf)>,
    /// The buffers being checked (or waiting to ask, or asking), and
    /// whether each is to be checked again once that's done.
    checks: HashMap<BufferId, bool>,
    /// The buffers to check once their save is over, with the observations
    /// of the editors showing each.
    after_save: HashMap<BufferId, Vec<Subscription>>,
    /// Whether `after_save` is being polled.
    polling: bool,
    /// The dirty buffers whose files changed, waiting to ask in turn.
    asks: VecDeque<Ask>,
    /// Whether a prompt is up: the window shows one at a time, and a
    /// second would replace the first.
    asking: bool,
    /// To the window becoming active.
    _activation: Subscription,
    #[cfg(test)]
    pub(crate) test: TestCounts,
}

impl DiskSync {
    /// Checks the open buffers each time `window` becomes active.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workbench>) -> Self {
        let activation = cx.observe_window_activation(window, |workbench, window, cx| {
            if window.is_window_active() {
                workbench.check_open_files(window, cx);
            }
        });
        Self {
            canonical: HashMap::new(),
            checks: HashMap::new(),
            after_save: HashMap::new(),
            polling: false,
            asks: VecDeque::new(),
            asking: false,
            _activation: activation,
            #[cfg(test)]
            test: TestCounts::default(),
        }
    }
}

/// What a watcher batch is matched against: an editor of a file, or a
/// buffer a lane holds with no editor.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Watched {
    Editor(EntityId),
    Lane(BufferId),
}

/// What a check acts on: an editor of the buffer, else, for a buffer a lane
/// holds with no editor, the lanes' model of it, which a save never runs
/// on and which is never dirty. A check begun on the lanes' model goes on
/// in an editor that takes the buffer meanwhile.
#[derive(Clone)]
enum Holder {
    Editor(Entity<EditorView>),
    Lane(BufferId),
}

/// A check of `buffer`, begun when its stamp was `expected` and its file
/// `path`.
#[derive(Clone)]
struct Check {
    buffer: BufferId,
    expected: Option<DiskStamp>,
    /// What it checks: a step landing after the buffer was given another
    /// path (its file renamed) is about a file no longer its own.
    path: Rc<Path>,
}

/// A dirty buffer's changed file, to ask about.
struct Ask {
    check: Check,
    file: DecodedFile,
    stamp: DiskStamp,
}

/// A check's next step, decided on the main thread.
enum Next {
    Done,
    /// The file changed: read it.
    Read(PathBuf),
}

impl Workbench {
    /// A watcher batch: checks the buffers whose files it names, compared
    /// by canonical path, or every one for a rescan or a large batch.
    pub(crate) fn disk_fs_changed(
        &mut self,
        changes: &[FsChange],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if changes.contains(&FsChange::Rescan) || changes.len() > MAX_BATCH_PATHS {
            self.check_open_files(window, cx);
            return;
        }
        let editors = self.file_editors(cx);
        let open: HashSet<Watched> = (editors.iter())
            .map(|editor| Watched::Editor(editor.entity_id()))
            .collect();
        let canonical = &mut self.disk_sync.canonical;
        canonical.retain(|editor, _| open.contains(editor));
        let mut watched: Vec<(Watched, PathBuf, Option<PathBuf>)> = (editors.iter())
            .filter_map(|editor| {
                let path = editor.read(cx).model().path()?.to_owned();
                let watched = Watched::Editor(editor.entity_id());
                let cached = (canonical.get(&watched))
                    .filter(|(cached, _)| *cached == path)
                    .map(|(_, canonical)| canonical.clone());
                Some((watched, path, cached))
            })
            .collect();
        // A lane buffer's key is its file's identity already.
        let lanes = self.editorless_lane_buffers(cx);
        watched.extend(
            (lanes.into_iter())
                .map(|(buffer, key)| (Watched::Lane(buffer), key.clone(), Some(key))),
        );
        let changed: Vec<PathBuf> = (changes.iter())
            .filter_map(|change| match change {
                FsChange::Path(path) => Some(path.clone()),
                FsChange::Rescan => None,
            })
            .collect();
        if watched.is_empty() || changed.is_empty() {
            return;
        }
        let host = self.hosts.fs.clone();
        let matching = cx.background_spawn(async move { matching(&*host, watched, changed) });
        cx.spawn_in(window, async move |workbench, cx| {
            let (resolved, matched) = matching.await;
            workbench
                .update_in(cx, |workbench, window, cx| {
                    for (watched, path, canonical) in resolved {
                        let canonical = (path, canonical);
                        workbench.disk_sync.canonical.insert(watched, canonical);
                    }
                    let editors = (workbench.file_editors(cx).into_iter())
                        .filter(|editor| matched.contains(&Watched::Editor(editor.entity_id())))
                        .map(Holder::Editor);
                    // A lane's buffer matched is checked on whoever holds it
                    // now: an editor that took it while the match ran, too.
                    let lanes = (matched.iter())
                        .filter_map(|watched| match watched {
                            Watched::Lane(buffer) => workbench.holder(*buffer, cx),
                            Watched::Editor(_) => None,
                        })
                        .collect::<Vec<_>>();
                    let holders: Vec<Holder> = editors.chain(lanes).collect();
                    workbench.check_buffers(holders.into_iter(), window, cx);
                })
                .ok();
        })
        .detach();
    }

    /// The editors showing `buffer`, a diff view's working side among them.
    fn buffer_editors(&self, buffer: BufferId, cx: &gpui::App) -> Vec<Entity<EditorView>> {
        let mut editors = self.file_editors(cx);
        editors.retain(|editor| editor.read(cx).model().buffer().id() == buffer);
        editors
    }

    /// What a check of `buffer` acts on now: an editor of it, else the
    /// lanes' model of it, if a lane holds it.
    fn holder(&self, buffer: BufferId, cx: &gpui::App) -> Option<Holder> {
        match self.buffer_editors(buffer, cx).into_iter().next() {
            Some(editor) => Some(Holder::Editor(editor)),
            None => (self.lane_buffers(cx).borrow().holds(buffer)).then_some(Holder::Lane(buffer)),
        }
    }

    /// Reads `holder`'s model.
    fn read_model<R>(
        &self,
        holder: &Holder,
        cx: &gpui::App,
        read: impl FnOnce(&fe_editor::EditorModel) -> R,
    ) -> Option<R> {
        match holder {
            Holder::Editor(editor) => Some(read(editor.read(cx).model())),
            Holder::Lane(buffer) => self
                .lane_buffers(cx)
                .borrow()
                .with_model(*buffer, |model| read(model)),
        }
    }

    /// Changes `holder`'s model; the workbench passes an editor's
    /// notification on to its splits, and counts a lane buffer's hunks
    /// again.
    fn update_model(
        &mut self,
        holder: &Holder,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut fe_editor::EditorModel),
    ) {
        match holder {
            Holder::Editor(editor) => editor.update(cx, |editor, cx| {
                update(editor.model_mut());
                cx.notify();
            }),
            Holder::Lane(buffer) => {
                let buffers = self.lane_buffers(cx);
                buffers.borrow_mut().with_model_mut(*buffer, update);
                // As an editor's edit does (`Workbench::editor_changed`):
                // the panel lists the turn it shows again too.
                if self.ai_changes.is_some() {
                    self.sync_ai_changes(cx);
                } else {
                    self.sync_lanes(cx);
                }
            }
        }
    }

    /// Checks every open buffer that has a file, and every lane buffer.
    pub(crate) fn check_open_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editors = self.file_editors(cx).into_iter().map(Holder::Editor);
        let lanes =
            (self.editorless_lane_buffers(cx).into_iter()).map(|(buffer, _)| Holder::Lane(buffer));
        let holders: Vec<Holder> = editors.chain(lanes).collect();
        self.check_buffers(holders.into_iter(), window, cx);
    }

    /// Checks the buffers `holders` hold, each once.
    fn check_buffers(
        &mut self,
        holders: impl Iterator<Item = Holder>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut seen = HashSet::new();
        for holder in holders {
            let buffer = self.read_model(&holder, cx, |model| model.buffer().id());
            if buffer.is_some_and(|buffer| seen.insert(buffer)) {
                self.check_file(&holder, window, cx);
            }
        }
    }

    /// Compares the file of `holder`'s buffer with the buffer's stamp, in
    /// the background, and acts on what changed. Once more after the check
    /// running, if one is; after the save, if one runs. A buffer that
    /// doesn't know the file it came from (see
    /// [`Buffer::disk_stamp_known`]) isn't checked, as a save doesn't check
    /// it either.
    fn check_file(&mut self, holder: &Holder, window: &mut Window, cx: &mut Context<Self>) {
        let check = self.read_model(holder, cx, |model| {
            let path = model.path()?;
            (model.buffer().disk_stamp_known()).then(|| Check {
                buffer: model.buffer().id(),
                expected: model.buffer().disk_stamp(),
                path: Rc::from(path),
            })
        });
        let Some(check) = check.flatten() else {
            return;
        };
        let path = check.path.to_path_buf();
        if let Some(again) = self.disk_sync.checks.get_mut(&check.buffer) {
            *again = true;
            return;
        }
        if let Holder::Editor(editor) = holder
            && editor.read(cx).is_saving()
        {
            self.check_after_save(check.buffer, window, cx);
            return;
        }
        self.disk_sync.checks.insert(check.buffer, false);
        #[cfg(test)]
        let ((stat_ran, stat_gate), (read_ran, read_gate)) = {
            let test = &mut self.disk_sync.test;
            test.checks += 1;
            (test.job(false, cx), test.job(true, cx))
        };
        let stat_path = path.clone();
        let host = self.hosts.fs.clone();
        let read_host = host.clone();
        let stat = cx.background_spawn(async move {
            let stat = (host.stat(&stat_path)).map(|stat| stat.map(|stat| stat.stamp));
            #[cfg(test)]
            {
                stat_ran();
                stat_gate.await;
            }
            stat
        });
        cx.spawn_in(window, async move |workbench, cx| {
            let stat = stat.await;
            let next = workbench.update_in(cx, |workbench, window, cx| {
                workbench.stat_landed(check.clone(), path, stat, window, cx)
            });
            let Ok(Next::Read(path)) = next else {
                return;
            };
            let read = cx
                .background_spawn(async move {
                    let read = (read_host.read(&path))
                        .and_then(|(bytes, stamp)| Ok((Buffer::read_bytes(&bytes)?, stamp)));
                    #[cfg(test)]
                    {
                        read_ran();
                        read_gate.await;
                    }
                    read
                })
                .await;
            workbench
                .update_in(cx, |workbench, window, cx| {
                    workbench.read_landed(check, read, window, cx)
                })
                .ok();
        })
        .detach();
    }

    /// Checks `buffer` once the save of it running is over: as an editor of
    /// it is notified then, or, if none is (the one saving closed), when
    /// the poll finds it over.
    fn check_after_save(&mut self, buffer: BufferId, window: &mut Window, cx: &mut Context<Self>) {
        if self.disk_sync.after_save.contains_key(&buffer) {
            return;
        }
        let observed = (self.buffer_editors(buffer, cx).iter())
            .map(|editor| {
                cx.observe_in(editor, window, move |workbench, _, window, cx| {
                    workbench.save_maybe_over(buffer, window, cx)
                })
            })
            .collect();
        self.disk_sync.after_save.insert(buffer, observed);
        if self.disk_sync.polling {
            return;
        }
        self.disk_sync.polling = true;
        cx.spawn_in(window, async move |workbench, cx| {
            loop {
                cx.background_executor().timer(SAVE_POLL).await;
                let waiting = workbench.update_in(cx, |workbench, window, cx| {
                    let waiting: Vec<_> = workbench.disk_sync.after_save.keys().copied().collect();
                    for buffer in waiting {
                        workbench.save_maybe_over(buffer, window, cx);
                    }
                    let waiting = !workbench.disk_sync.after_save.is_empty();
                    workbench.disk_sync.polling = waiting;
                    waiting
                });
                if !matches!(waiting, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Checks `buffer`, if it waits for its save and that's over.
    fn save_maybe_over(&mut self, buffer: BufferId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.disk_sync.after_save.contains_key(&buffer) {
            return;
        }
        let editor = self.buffer_editors(buffer, cx).into_iter().next();
        if editor
            .as_ref()
            .is_some_and(|editor| editor.read(cx).is_saving())
        {
            return;
        }
        self.disk_sync.after_save.remove(&buffer);
        if let Some(holder) = self.holder(buffer, cx) {
            self.check_file(&holder, window, cx);
        }
    }

    /// What holds `check`'s buffer to act on, as a step of the check lands
    /// (see [`Holder`]). None if it's gone, if a save of it runs (the check
    /// then waits for the save), or if its stamp or path isn't the one the
    /// check began with (a save or reload landed meanwhile, or its file was
    /// renamed: the check starts over, on the path it has now).
    fn checked_holder(
        &mut self,
        check: &Check,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Holder> {
        let Some(holder) = self.holder(check.buffer, cx) else {
            self.disk_sync.checks.remove(&check.buffer);
            return None;
        };
        let stale = self.read_model(&holder, cx, |model| {
            model.buffer().disk_stamp() != check.expected || model.path() != Some(&*check.path)
        });
        let saving = matches!(&holder, Holder::Editor(editor) if editor.read(cx).is_saving());
        if saving {
            self.disk_sync.checks.remove(&check.buffer);
            self.check_after_save(check.buffer, window, cx);
            None
        } else if stale != Some(false) {
            self.disk_sync.checks.remove(&check.buffer);
            self.check_file(&holder, window, cx);
            None
        } else {
            Some(holder)
        }
    }

    /// The file's stamp, from the background: nothing to do if it's the
    /// buffer's; a missing file clears the buffer's stamp, so the next save
    /// recreates it without asking; else the file's to be read.
    fn stat_landed(
        &mut self,
        check: Check,
        path: PathBuf,
        stat: io::Result<Option<DiskStamp>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Next {
        let Some(holder) = self.checked_holder(&check, window, cx) else {
            return Next::Done;
        };
        let next = match stat {
            Ok(stamp) if stamp == check.expected => Next::Done,
            Ok(None) => {
                self.set_stamp(&holder, None, cx);
                Next::Done
            }
            Ok(Some(_)) => Next::Read(path),
            Err(_) => Next::Done,
        };
        if matches!(next, Next::Done) {
            self.finish_check(check.buffer, window, cx);
        }
        next
    }

    /// The changed file, read and decoded in the background: its text
    /// already the buffer's only takes its stamp; a clean buffer reloads; a
    /// dirty one asks, once no other prompt is up.
    fn read_landed(
        &mut self,
        check: Check,
        read: io::Result<(DecodedFile, DiskStamp)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(holder) = self.checked_holder(&check, window, cx) else {
            return;
        };
        let Ok((file, stamp)) = read else {
            self.finish_check(check.buffer, window, cx);
            return;
        };
        let read = self.read_model(&holder, cx, |model| {
            let buffer = model.buffer();
            let same = same_text(buffer.text(), &file.text);
            (same, buffer.is_dirty(), model.path().map(Path::to_owned))
        });
        let Some((same, dirty, path)) = read else {
            return;
        };
        if !same
            && let Some(history) = fe_gpui::pane_item::local_history(cx)
            && let Some(path) = path
        {
            fe_gpui::pane_item::record_history(
                history,
                path,
                file.text.clone(),
                Reason::External,
                cx.background_executor(),
            );
        }
        if same {
            self.set_stamp(&holder, Some(stamp), cx);
        } else if !dirty {
            self.reload(&holder, file, stamp, cx);
        } else {
            let ask = Ask { check, file, stamp };
            self.disk_sync.asks.push_back(ask);
            self.ask_next(window, cx);
            return;
        }
        self.finish_check(check.buffer, window, cx);
    }

    /// Asks about the next buffer waiting to, unless a prompt is up.
    fn ask_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while !self.disk_sync.asking {
            let Some(ask) = self.disk_sync.asks.pop_front() else {
                return;
            };
            let Some(holder) = self.checked_holder(&ask.check, window, cx) else {
                continue;
            };
            let read = self.read_model(&holder, cx, |model| {
                (model.is_dirty(), file_name(model.path()))
            });
            let Some((dirty, name)) = read else {
                continue;
            };
            if !dirty {
                // Saved or undone while it waited.
                self.reload(&holder, ask.file, ask.stamp, cx);
                self.finish_check(ask.check.buffer, window, cx);
                continue;
            }
            let buttons = [
                tr!("workbench-workbench-disk-reload"),
                tr!("workbench-workbench-disk-keep-mine"),
            ];
            let answer = window.prompt(
                PromptLevel::Warning,
                &tr!("workbench-workbench-disk-changed", name = name.as_str()),
                Some(&tr!("workbench-workbench-disk-changed-detail")),
                &[&*buttons[0], &*buttons[1]],
                cx,
            );
            self.disk_sync.asking = true;
            cx.spawn_in(window, async move |workbench, cx| {
                let answer = answer.await.ok();
                workbench
                    .update_in(cx, |workbench, window, cx| {
                        workbench.answered(ask, answer, window, cx)
                    })
                    .ok();
            })
            .detach();
        }
    }

    /// The answer about a dirty buffer: Reload takes the file's text, Keep
    /// Mine its stamp, so the next save overwrites it without asking. No
    /// answer (the prompt was replaced) changes nothing, so the next save
    /// still asks before it overwrites.
    fn answered(
        &mut self,
        ask: Ask,
        answer: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.disk_sync.asking = false;
        if let Some(holder) = self.checked_holder(&ask.check, window, cx) {
            match answer {
                Some(RELOAD) => self.reload(&holder, ask.file, ask.stamp, cx),
                Some(KEEP_MINE) => self.set_stamp(&holder, Some(ask.stamp), cx),
                _ => {}
            }
            self.finish_check(ask.check.buffer, window, cx);
        }
        self.ask_next(window, cx);
    }

    /// Ends `buffer`'s check, and checks it again if that was asked for
    /// meanwhile.
    fn finish_check(&mut self, buffer: BufferId, window: &mut Window, cx: &mut Context<Self>) {
        if self.disk_sync.checks.remove(&buffer) == Some(true)
            && let Some(holder) = self.holder(buffer, cx)
        {
            self.check_file(&holder, window, cx);
        }
    }

    /// Reloads `holder`'s buffer from `file`, as one undoable edit.
    fn reload(
        &mut self,
        holder: &Holder,
        file: DecodedFile,
        stamp: DiskStamp,
        cx: &mut Context<Self>,
    ) {
        self.update_model(holder, cx, |model| {
            model.reload(file, Some(stamp));
        });
    }

    fn set_stamp(&mut self, holder: &Holder, stamp: Option<DiskStamp>, cx: &mut Context<Self>) {
        match holder {
            Holder::Editor(editor) => editor.update(cx, |editor, _| {
                editor.model_mut().buffer_mut().set_disk_stamp(stamp)
            }),
            Holder::Lane(buffer) => {
                let buffers = self.lane_buffers(cx);
                (buffers.borrow_mut())
                    .with_model_mut(*buffer, |model| model.buffer_mut().set_disk_stamp(stamp));
            }
        }
    }
}

/// Whether `a` and `b` hold the same text.
fn same_text(a: &Text, b: &Text) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let (mut a, mut b) = (a.chunks().map(str::as_bytes), b.chunks().map(str::as_bytes));
    let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
    loop {
        if x.is_empty() {
            match a.next() {
                Some(chunk) => x = chunk,
                None => return true,
            }
            continue;
        }
        if y.is_empty() {
            match b.next() {
                Some(chunk) => y = chunk,
                None => return true,
            }
            continue;
        }
        let n = x.len().min(y.len());
        if x[..n] != y[..n] {
            return false;
        }
        (x, y) = (&x[n..], &y[n..]);
    }
}

/// Off the main thread: resolves each editor's path on `fs`, where it's not
/// cached, and each changed path, and returns the editors resolved, with
/// those whose files `changed` names, as given or resolved.
fn matching(
    fs: &dyn FsHost,
    editors: Vec<(Watched, PathBuf, Option<PathBuf>)>,
    changed: Vec<PathBuf>,
) -> (Vec<(Watched, PathBuf, PathBuf)>, HashSet<Watched>) {
    let mut resolved = Vec::new();
    let editors: Vec<(Watched, PathBuf, PathBuf)> = (editors.into_iter())
        .map(|(editor, path, cached)| {
            let canonical = cached.unwrap_or_else(|| {
                let canonical = canonicalize_on(fs, &path);
                resolved.push((editor, path.clone(), canonical.clone()));
                canonical
            });
            (editor, path, canonical)
        })
        .collect();
    let changed: HashSet<PathBuf> = (changed.into_iter())
        .flat_map(|path| [canonicalize_on(fs, &path), path])
        .collect();
    let matched = (editors.into_iter())
        .filter(|(_, path, canonical)| changed.contains(path) || changed.contains(canonical))
        .map(|(editor, _, _)| editor)
        .collect();
    (resolved, matched)
}

/// `path` with its symlinks resolved, on this machine; for a missing file,
/// its directory's.
pub(crate) fn canonicalize(path: &Path) -> PathBuf {
    canonicalize_on(&LocalFs, path)
}

/// [`canonicalize`], resolved on `fs`.
fn canonicalize_on(fs: &dyn FsHost, path: &Path) -> PathBuf {
    if let Ok(canonical) = fs.canonicalize(path) {
        return canonical;
    }
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => match fs.canonicalize(dir) {
            Ok(dir) => dir.join(name),
            Err(_) => path.to_owned(),
        },
        _ => path.to_owned(),
    }
}

/// What the tests count and hold.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestCounts {
    /// Buffers' checks started.
    pub(crate) checks: usize,
    /// Stats run, and of them those off the main thread.
    pub(crate) stats: std::sync::Arc<std::sync::Mutex<(usize, usize)>>,
    /// Reads run, and of them those off the main thread.
    pub(crate) reads: std::sync::Arc<std::sync::Mutex<(usize, usize)>>,
    /// While set, the stats (reads) of checks started from now wait, once
    /// run, for [`TestCounts::release`] before they land.
    pub(crate) hold_stats: bool,
    pub(crate) hold_reads: bool,
    held: Vec<futures::channel::oneshot::Sender<()>>,
}

#[cfg(test)]
impl TestCounts {
    /// What a stat or a read job calls as it runs, to count it, and the
    /// gate it then awaits.
    fn job(
        &mut self,
        read: bool,
        cx: &gpui::App,
    ) -> (
        impl FnOnce() + Send + 'static,
        impl Future<Output = ()> + Send + 'static,
    ) {
        let (release, gate) = futures::channel::oneshot::channel();
        match if read {
            self.hold_reads
        } else {
            self.hold_stats
        } {
            true => self.held.push(release),
            false => drop(release.send(())),
        }
        let count = if read { &self.reads } else { &self.stats }.clone();
        let executor = cx.background_executor().clone();
        let ran = move || {
            let mut count = count.lock().unwrap();
            count.0 += 1;
            count.1 += usize::from(!executor.is_main_thread());
        };
        (ran, async move {
            gate.await.ok();
        })
    }

    /// Lets the held jobs land, and holds no more.
    pub(crate) fn release(&mut self) {
        (self.hold_stats, self.hold_reads) = (false, false);
        for release in self.held.drain(..) {
            release.send(()).ok();
        }
    }
}

#[cfg(test)]
#[path = "disk_sync_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "disk_sync_rename_tests.rs"]
mod disk_sync_rename_tests;

#[cfg(test)]
#[path = "local_history_record_tests.rs"]
mod local_history_record_tests;
