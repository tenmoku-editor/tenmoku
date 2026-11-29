//! A workbench given its hosts (T442, D § 5): a wrapper over this
//! machine's hosts that records every call sees the project tree's
//! listings, operations and their undo, Quick Open, Find in Files and
//! project replace go through it, and DiskSync acts on what the host says
//! of a file (D § 7, "Stamp conflicts"), whatever the disk here holds.
//!
//! A search's matching lines are read again through the host too, and
//! Quick Open's list is cancelled through it and walked again after a host
//! fails it (review round 1: F1–F3).
//!
//! The project panel's watch isn't started in tests (GPUI's test scheduler
//! rejects its thread's wakeups), so the watch's forwarding is tested on
//! its own, as is Quick Open's cancelling of a list a host is making.

use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_config::recent::ProjectLocation;
use fe_gpui::{EditorSettings, EditorTheme, EditorView, commands::RunCommand};
use fe_host::{
    Beneath, BeneathRefused, Created, DirEntry, DiskStamp, FilesStream, FilesSummary, FsChange,
    FsHost, HostSet, ListReply, ListRequest, OpenRead, Placed, ReadAt, SearchFailed, SearchFilter,
    SearchHost, SearchOptions, SearchQuery, SearchStream, Stat, Stream, Subscription, TrashRecord,
    WatchHost, WriteError, WriteExpect,
};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{panel, rows};
use crate::{Launch, ProjectPanel, SearchPanel, Workbench};

/// A call a host was made: its trait and name, and the path it named.
type Call = (&'static str, PathBuf);

/// What a [`Recording`] serves in place of the disk: a file's bytes and
/// stamp, by path.
type Served = HashMap<PathBuf, (Vec<u8>, DiskStamp)>;

/// How the next file list a [`Recording`] makes fails.
#[derive(Clone)]
enum FailFiles {
    /// At once, listing nothing.
    Now,
    /// After a batch of these paths.
    AfterBatch(Vec<PathBuf>),
}

/// The workbench's local hosts, every call recorded, the files in `served`
/// read and stat'd from there rather than from the disk, and the next file
/// list failed as `fail_files` says.
#[derive(Clone)]
struct Recording {
    inner: HostSet,
    calls: Arc<Mutex<Vec<Call>>>,
    served: Arc<Mutex<Served>>,
    fail_files: Arc<Mutex<Option<FailFiles>>>,
}

/// Bytes served as a file open to read at offsets.
struct InMemory(Vec<u8>);

impl ReadAt for InMemory {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(self.0.len());
        let read = buf.len().min(self.0.len() - start);
        buf[..read].copy_from_slice(&self.0[start..start + read]);
        Ok(read)
    }
}

impl Recording {
    fn new() -> Self {
        Recording {
            inner: crate::local_hosts(),
            calls: Arc::default(),
            served: Arc::default(),
            fail_files: Arc::default(),
        }
    }

    /// Fails the next file list as `fail` says.
    fn fail_next_files(&self, fail: FailFiles) {
        *self.fail_files.lock().unwrap() = Some(fail);
    }

    /// A window's hosts, each this one.
    fn hosts(&self) -> HostSet {
        HostSet {
            fs: Arc::new(self.clone()),
            watch: Arc::new(self.clone()),
            search: Arc::new(self.clone()),
            process: self.inner.process.clone(),
            pty: self.inner.pty.clone(),
        }
    }

    fn record(&self, call: &'static str, path: &Path) {
        let mut calls = self.calls.lock().unwrap();
        calls.push((call, path.to_owned()));
    }

    /// The calls made so far, oldest first.
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    /// Whether `call` was made naming `path`.
    fn made(&self, call: &str, path: &Path) -> bool {
        (self.calls().iter()).any(|(made, named)| *made == call && named == path)
    }

    /// Serves `bytes`, with `stamp`, as the file at `path`.
    fn serve(&self, path: &Path, bytes: impl AsRef<[u8]>, stamp: DiskStamp) {
        let mut served = self.served.lock().unwrap();
        served.insert(path.to_owned(), (bytes.as_ref().to_vec(), stamp));
    }

    fn served(&self, path: &Path) -> Option<(Vec<u8>, DiskStamp)> {
        self.served.lock().unwrap().get(path).cloned()
    }
}

impl FsHost for Recording {
    fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
        self.record("fs.read", path);
        match self.served(path) {
            Some(served) => Ok(served),
            None => self.inner.fs.read(path),
        }
    }

    fn write_atomic(
        &self,
        path: &Path,
        bytes: &[u8],
        expect: WriteExpect,
    ) -> Result<DiskStamp, WriteError> {
        self.record("fs.write_atomic", path);
        self.inner.fs.write_atomic(path, bytes, expect)
    }

    fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
        self.record("fs.stat", path);
        let stat = self.inner.fs.stat(path)?;
        Ok(match (stat, self.served(path)) {
            (Some(stat), Some((_, stamp))) => Some(Stat { stamp, ..stat }),
            (stat, _) => stat,
        })
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        self.record("fs.list_dir", path);
        self.inner.fs.list_dir(path)
    }

    fn open_read(&self, path: &Path, how: &OpenRead) -> io::Result<Box<dyn ReadAt>> {
        self.record("fs.open_read", path);
        match self.served(path) {
            Some((bytes, _)) => Ok(Box::new(InMemory(bytes))),
            None => self.inner.fs.open_read(path, how),
        }
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.record("fs.canonicalize", path);
        self.inner.fs.canonicalize(path)
    }

    fn list_tree(&self, request: &ListRequest) -> ListReply {
        self.record("fs.list_tree", &request.dir());
        self.inner.fs.list_tree(request)
    }

    fn create_recorded(
        &self,
        root: &Path,
        dir: &Path,
        name: &str,
        contents: &[u8],
        folder: bool,
    ) -> io::Result<Created> {
        self.record("fs.create_recorded", &dir.join(name));
        self.inner
            .fs
            .create_recorded(root, dir, name, contents, folder)
    }

    fn rename(&self, root: &Path, from: &Path, new_name: &str) -> io::Result<PathBuf> {
        self.record("fs.rename", from);
        self.inner.fs.rename(root, from, new_name)
    }

    fn duplicate_recorded(&self, root: &Path, path: &Path) -> io::Result<Placed> {
        self.record("fs.duplicate_recorded", path);
        self.inner.fs.duplicate_recorded(root, path)
    }

    fn copy_into_recorded(&self, root: &Path, path: &Path, dir: &Path) -> io::Result<Placed> {
        self.record("fs.copy_into_recorded", path);
        self.inner.fs.copy_into_recorded(root, path, dir)
    }

    fn paste_name(
        &self,
        root: &Path,
        path: &Path,
        dir: &Path,
        planned: &[OsString],
    ) -> io::Result<OsString> {
        self.record("fs.paste_name", path);
        self.inner.fs.paste_name(root, path, dir, planned)
    }

    fn move_into(&self, root: &Path, from: &Path, dir: &Path, name: &OsStr) -> io::Result<PathBuf> {
        self.record("fs.move_into", from);
        self.inner.fs.move_into(root, from, dir, name)
    }

    fn trash_recorded(&self, root: &Path, paths: &[PathBuf]) -> io::Result<Vec<TrashRecord>> {
        for path in paths {
            self.record("fs.trash_recorded", path);
        }
        self.inner.fs.trash_recorded(root, paths)
    }

    fn restores_from_trash(&self) -> bool {
        self.inner.fs.restores_from_trash()
    }

    fn restore(&self, root: &Path, trashed: &mut TrashRecord) -> io::Result<PathBuf> {
        self.record("fs.restore", &trashed.path);
        self.inner.fs.restore(root, trashed)
    }

    fn in_trash(&self, trashed: &TrashRecord) -> io::Result<bool> {
        self.record("fs.in_trash", &trashed.path);
        self.inner.fs.in_trash(trashed)
    }

    fn exists(&self, root: &Path, path: &Path) -> io::Result<bool> {
        self.record("fs.exists", path);
        self.inner.fs.exists(root, path)
    }

    fn truncate(&self, root: &Path, path: &Path) -> io::Result<()> {
        self.record("fs.truncate", path);
        self.inner.fs.truncate(root, path)
    }

    fn beneath(&self, root: &Path) -> io::Result<Beneath> {
        self.record("fs.beneath", root);
        self.inner.fs.beneath(root)
    }

    fn check_beneath(&self, beneath: &Beneath, rel: &Path) -> Result<(), BeneathRefused> {
        self.record("fs.check_beneath", rel);
        self.inner.fs.check_beneath(beneath, rel)
    }

    fn read_beneath(
        &self,
        beneath: &Beneath,
        rel: &Path,
    ) -> Result<(Vec<u8>, DiskStamp), BeneathRefused> {
        self.record("fs.read_beneath", rel);
        self.inner.fs.read_beneath(beneath, rel)
    }

    fn write_beneath(
        &self,
        beneath: &Beneath,
        rel: &Path,
        bytes: &[u8],
        read: DiskStamp,
    ) -> Result<DiskStamp, BeneathRefused> {
        self.record("fs.write_beneath", rel);
        self.inner.fs.write_beneath(beneath, rel, bytes, read)
    }
}

impl WatchHost for Recording {
    fn watch(&self, root: &Path) -> io::Result<Subscription<Vec<FsChange>>> {
        self.record("watch.watch", root);
        self.inner.watch.watch(root)
    }
}

impl SearchHost for Recording {
    fn search(
        &self,
        root: &Path,
        query: &SearchQuery,
        options: &SearchOptions,
        filter: &SearchFilter,
    ) -> SearchStream {
        self.record("search.search", root);
        self.inner.search.search(root, query, options, filter)
    }

    fn files(&self, root: &Path, filter: &SearchFilter) -> FilesStream {
        self.record("search.files", root);
        let failed = || Err(SearchFailed::Io(io::ErrorKind::BrokenPipe.into()));
        match self.fail_files.lock().unwrap().take() {
            None => self.inner.search.files(root, filter),
            Some(FailFiles::Now) => Stream::ended_with(failed()),
            Some(FailFiles::AfterBatch(batch)) => {
                let (sender, stream) = Stream::channel(1);
                assert!(sender.send(batch));
                sender.end(failed());
                stream
            }
        }
    }
}

/// Files at `paths` (relative, `/`-separated) holding `text`, a path
/// ending in `/` a folder, under a temporary folder; and its canonical
/// path.
fn project(paths: &[&str], text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix("fe-workbench-hosts-")
        .tempdir()
        .unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    for rel in paths {
        let path = root.join(rel);
        if rel.ends_with('/') {
            fs::create_dir_all(path).unwrap();
            continue;
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    (dir, root)
}

/// A workbench on `root` given `hosts`'s hosts, in an active headless
/// window, focused as the app focuses it.
fn open<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
    hosts: &Recording,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let hosts = hosts.hosts();
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let settings = EditorSettings::default();
        Workbench::with_hosts(launch, hosts, theme, settings, window, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    draw(cx);
    (workbench, cx)
}

/// Lets background work land, then draws a frame.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Focuses the project tree, as `dock.show_project` does.
fn focus_tree(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<ProjectPanel> {
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    cx.simulate_keystrokes("cmd-shift-e");
    draw(cx);
    panel(workbench, cx)
}

/// Selects `path`'s row, its folders expanded.
fn select(panel: &Entity<ProjectPanel>, path: &Path, cx: &mut VisualTestContext) {
    panel.update(cx, |panel, cx| panel.reveal(path.to_owned(), cx));
    draw(cx);
}

/// Runs the tree's command `id`, as a key bound in it would.
fn run_in_tree(id: &str, cx: &mut VisualTestContext) {
    let context = ContextStack::new()
        .with(ContextFrame::new("workbench"))
        .with(ContextFrame::new("project_panel"));
    let run = RunCommand(Invocation::of(id).unwrap().context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// Runs `command` as a key would: on the focused element, in the context
/// its key contexts make.
fn run_focused(command: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let context: ContextStack = (window.context_stack().iter())
            .map(|context| ContextFrame::new(context.primary().map_or("", |entry| &entry.key)))
            .collect();
        let run = RunCommand(Invocation::of(command).unwrap().context(context));
        window.dispatch_action(Box::new(run), cx);
    });
    draw(cx);
}

/// Types `text` in the focused name field, and runs it.
fn name(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input(text);
    cx.simulate_keystrokes("enter");
    draw(cx);
}

/// Moves the selected row to the Trash, answering the question.
fn trash_selected(cx: &mut VisualTestContext) {
    run_in_tree("project_panel.delete", cx);
    cx.simulate_prompt_answer("Move to Trash");
    draw(cx);
}

/// The tree's rows, by name.
fn names(panel: &Entity<ProjectPanel>, cx: &mut VisualTestContext) -> Vec<String> {
    rows(panel, cx).into_iter().map(|(_, name)| name).collect()
}

/// Search, shown and focused, on one walker thread, with `query` run.
fn search_for(
    workbench: &Entity<Workbench>,
    query: &str,
    cx: &mut VisualTestContext,
) -> Entity<SearchPanel> {
    let search = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).search().clone()
    });
    search.update(cx, |search, _| {
        search.set_options(SearchOptions {
            threads: 1,
            ..SearchOptions::default()
        })
    });
    cx.simulate_keystrokes("cmd-shift-f");
    cx.simulate_keystrokes("cmd-backspace");
    cx.simulate_input(query);
    cx.simulate_keystrokes("enter");
    draw(cx);
    search
}

/// Opens `path` in the active pane and lets it load.
fn open_file(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let opened = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(opened, window, cx)));
    draw(cx);
    workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("an editor is open")
}

fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.model().text().to_string())
}

fn stamp(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Option<DiskStamp> {
    editor.read_with(cx, |editor, _| editor.model().buffer().disk_stamp())
}

/// `stamp` for a file of `len` bytes written later: another file's, as the
/// buffer sees it.
// Off unix a DiskStamp is only len and modified, so the update has nothing left.
#[cfg_attr(not(unix), allow(clippy::needless_update))]
fn later(stamp: DiskStamp, len: usize) -> DiskStamp {
    DiskStamp {
        len: len as u64,
        modified: stamp.modified + Duration::from_secs(60),
        ..stamp
    }
}

/// Checks the open files against the disk, as the window becoming active
/// does.
fn check_open_files(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.check_open_files(window, cx)
    });
    draw(cx);
}

#[gpui::test]
fn a_workbench_holds_its_location_and_the_hosts_chosen_from_it(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["a.txt"], "a\n");
    let local = ProjectLocation::Local(root.clone());
    assert!(crate::hosts_for(&local).is_ok());
    let remote = ProjectLocation::parse("ssh://neon/home/me/app").unwrap();
    assert!(crate::hosts_for(&remote).is_err());

    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    let location = workbench.read_with(cx, |workbench, _| workbench.location().cloned());
    assert_eq!(location, Some(local));
}

#[gpui::test]
fn a_new_root_keeps_the_hosts(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["a.txt"], "a\n");
    let (_other_dir, other) = project(&["src/lib.rs"], "lib\n");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.set_root(other.clone(), window, cx)
    });
    draw(cx);
    let panel = focus_tree(&workbench, cx);

    select(&panel, &other.join("src/lib.rs"), cx);

    assert!(
        hosts.made("fs.list_tree", &other.join("src")),
        "{:?}",
        hosts.calls()
    );
    let location = workbench.read_with(cx, |workbench, _| workbench.location().cloned());
    assert_eq!(location, Some(ProjectLocation::Local(other)));
}

#[gpui::test]
fn expanding_a_folder_lists_it_through_the_host(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["src/lib.rs"], "lib\n");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    let panel = focus_tree(&workbench, cx);

    select(&panel, &root.join("src/lib.rs"), cx);

    assert!(
        hosts.made("fs.list_tree", &root.join("src")),
        "{:?}",
        hosts.calls()
    );
    assert_eq!(names(&panel, cx), ["src", "lib.rs"]);
}

#[gpui::test]
fn a_new_file_is_made_through_the_host(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["kept.txt"], "kept\n");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    focus_tree(&workbench, cx);

    run_in_tree("project_panel.new_file", cx);
    name("new.rs", cx);

    let made = root.join("new.rs");
    assert!(
        hosts.made("fs.create_recorded", &made),
        "{:?}",
        hosts.calls()
    );
    assert!(made.is_file());
}

#[gpui::test]
fn a_rename_goes_through_the_host(cx: &mut TestAppContext) {
    // No extension, so the field's selection is the whole name.
    let (_dir, root) = project(&["notes"], "a\n");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    let panel = focus_tree(&workbench, cx);
    select(&panel, &root.join("notes"), cx);

    run_in_tree("project_panel.rename", cx);
    name("todo", cx);

    assert!(
        hosts.made("fs.rename", &root.join("notes")),
        "{:?}",
        hosts.calls()
    );
    assert!(root.join("todo").is_file());
    assert_eq!(names(&panel, cx), ["todo"]);
}

#[gpui::test]
fn a_move_to_the_trash_goes_through_the_host(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["a.txt", "kept.txt"], "a\n");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    let panel = focus_tree(&workbench, cx);
    select(&panel, &root.join("a.txt"), cx);

    trash_selected(cx);

    let trashed = root.join("a.txt");
    assert!(
        hosts.made("fs.trash_recorded", &trashed),
        "{:?}",
        hosts.calls()
    );
    assert!(!trashed.exists());
    assert_eq!(names(&panel, cx), ["kept.txt"]);
}

#[gpui::test]
fn undoing_a_trash_puts_it_back_through_the_host(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["a.txt", "kept.txt"], "a\n");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    let panel = focus_tree(&workbench, cx);
    select(&panel, &root.join("a.txt"), cx);
    trash_selected(cx);

    run_in_tree("project_panel.undo", cx);

    let path = root.join("a.txt");
    assert!(hosts.made("fs.in_trash", &path), "{:?}", hosts.calls());
    assert!(hosts.made("fs.restore", &path), "{:?}", hosts.calls());
    assert_eq!(fs::read_to_string(&path).unwrap(), "a\n");
    assert_eq!(names(&panel, cx), ["a.txt", "kept.txt"]);
}

#[gpui::test]
fn undoing_a_new_file_trashes_it_through_the_host(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["kept.txt"], "kept\n");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    focus_tree(&workbench, cx);
    run_in_tree("project_panel.new_file", cx);
    name("new.rs", cx);
    // The new file opened, focused: back to the tree.
    let panel = focus_tree(&workbench, cx);

    run_in_tree("project_panel.undo", cx);

    let made = root.join("new.rs");
    assert!(
        hosts.made("fs.trash_recorded", &made),
        "{:?}",
        hosts.calls()
    );
    assert!(!made.exists());
    assert_eq!(names(&panel, cx), ["kept.txt"]);
}

#[gpui::test]
fn quick_open_lists_the_files_through_the_host(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["src/lib.rs", "notes.txt"], "x\n");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);

    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("lib");
    draw(cx);

    assert!(hosts.made("search.files", &root), "{:?}", hosts.calls());
    let picker = workbench.read_with(cx, |workbench, _| workbench.quick_open().clone());
    let found = picker.read_with(cx, |picker, _| {
        (picker.delegate.matches().iter())
            .map(|found| found.path.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(found, ["src/lib.rs"]);
}

#[gpui::test]
fn find_in_files_searches_through_the_host(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["a.rs", "b.rs"], "");
    fs::write(root.join("a.rs"), "foo\n").unwrap();
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);

    let search = search_for(&workbench, "foo", cx);

    assert!(hosts.made("search.search", &root), "{:?}", hosts.calls());
    let status = search.read_with(cx, |search, _| search.status_text());
    assert_eq!(status.as_deref(), Some("1 result in 1 file"));
}

#[gpui::test]
fn a_project_replace_reads_and_writes_through_the_host(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["a.rs"], "foo\n");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    let search = search_for(&workbench, "foo", cx);
    let replace = search.read_with(cx, |search, _| search.replace_input().clone());
    replace.update(cx, |input, cx| input.set_text("bar", cx));
    let input = search.read_with(cx, |search, _| search.input().clone());
    cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
    draw(cx);

    run_focused("search.replace_all", cx);
    cx.simulate_prompt_answer("Replace");
    draw(cx);

    let rel = Path::new("a.rs");
    assert!(hosts.made("fs.beneath", &root), "{:?}", hosts.calls());
    for call in ["fs.check_beneath", "fs.read_beneath", "fs.write_beneath"] {
        assert!(hosts.made(call, rel), "{call}: {:?}", hosts.calls());
    }
    assert_eq!(fs::read_to_string(root.join("a.rs")).unwrap(), "bar\n");
}

#[gpui::test]
fn disk_sync_reloads_a_clean_buffer_from_what_the_host_says(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["a.txt"], "mine\n");
    let path = root.join("a.txt");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    let editor = open_file(&workbench, &path, cx);
    let read = stamp(&editor, cx).expect("read from disk");
    // The host's file changed; the disk here didn't.
    let theirs = later(read, "theirs\n".len());
    hosts.serve(&path, "theirs\n", theirs);

    check_open_files(&workbench, cx);

    assert!(hosts.made("fs.stat", &path), "{:?}", hosts.calls());
    assert!(hosts.made("fs.read", &path), "{:?}", hosts.calls());
    assert_eq!(text(&editor, cx), "theirs\n");
    assert_eq!(stamp(&editor, cx), Some(theirs));
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine\n");
}

#[gpui::test]
fn disk_sync_asks_over_unsaved_changes_and_keeps_mine(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["a.txt"], "mine\n");
    let path = root.join("a.txt");
    let hosts = Recording::new();
    let (workbench, cx) = open(cx, &root, &hosts);
    let editor = open_file(&workbench, &path, cx);
    let read = stamp(&editor, cx).expect("read from disk");
    editor.update(cx, |editor, cx| {
        editor.model_mut().insert("edit ");
        cx.notify();
    });
    let theirs = later(read, "theirs\n".len());
    hosts.serve(&path, "theirs\n", theirs);

    check_open_files(&workbench, cx);
    assert!(cx.pending_prompt().is_some(), "Reload or Keep Mine");
    cx.simulate_prompt_answer("Keep Mine");
    draw(cx);

    assert_eq!(text(&editor, cx), "edit mine\n");
    // The next save overwrites the host's file without asking.
    assert_eq!(stamp(&editor, cx), Some(theirs));
}

#[test]
fn a_watch_is_forwarded_until_its_source_goes() {
    let (send, batches) = mpsc::channel();
    let batch = vec![FsChange::Path(PathBuf::from("/root/a.txt"))];
    send.send(batch.clone()).unwrap();
    // The source is what sends: dropping it ends the watch.
    let watch = Subscription::new(batches, send);
    let (sender, forwarded) = async_channel::unbounded();

    let source = crate::project_panel::forward(watch, sender).expect("a thread");

    assert_eq!(forwarded.recv_blocking().unwrap(), batch);
    drop(source);
    assert!(forwarded.recv_blocking().is_err(), "the forwarding ended");
}

/// The paths Quick Open matches for its query now.
fn quick_open_paths(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    let picker = workbench.read_with(cx, |workbench, _| workbench.quick_open().clone());
    picker.read_with(cx, |picker, _| {
        (picker.delegate.matches().iter())
            .map(|found| found.path.clone())
            .collect()
    })
}

/// The walks Quick Open started.
fn quick_open_walks(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> usize {
    let picker = workbench.read_with(cx, |workbench, _| workbench.quick_open().clone());
    picker.read_with(cx, |picker, _| picker.delegate.walks)
}

/// Opens Quick Open and types `query`.
fn quick_open(query: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input(query);
    draw(cx);
}

#[gpui::test]
fn a_found_lines_offsets_are_decoded_from_the_hosts_file(cx: &mut TestAppContext) {
    // Past the preview's 512 bytes, so the line is read again. Its bytes
    // aren't UTF-8, so it reads as windows-1252, where 0xFF is ÿ, 2 bytes
    // once decoded: one before the match on disk, three on the host.
    let disk = [b"\xff".as_slice(), &[b'a'; 600], b"foo\n"].concat();
    let host = [b"\xff\xff\xff".as_slice(), &[b'a'; 598], b"foo\n"].concat();
    let (_dir, root) = project(&["a.txt"], "");
    let path = root.join("a.txt");
    fs::write(&path, &disk).unwrap();
    let hosts = Recording::new();
    hosts.serve(&path, host, DiskStamp::of(&path).unwrap().unwrap());
    let (workbench, cx) = open(cx, &root, &hosts);

    let search = search_for(&workbench, "foo", cx);

    assert!(hosts.made("fs.open_read", &path), "{:?}", hosts.calls());
    let ranges = search.read_with(cx, |search, _| {
        (search.results().iter())
            .flat_map(|file| file.lines.iter().flat_map(|line| line.ranges.clone()))
            .collect::<Vec<_>>()
    });
    // Three ÿs of 2 bytes and 598 bytes; the disk's would start at 602.
    assert_eq!(
        ranges,
        vec![Range {
            start: 604,
            end: 607
        }]
    );
}

#[gpui::test]
fn a_grep_counts_columns_in_the_hosts_file(cx: &mut TestAppContext) {
    // A long line, so its columns are counted in it read again: 300 two-byte
    // chars before the match on disk, 600 one-byte chars on the host.
    let disk = format!("{} foo\n", "\u{e9}".repeat(300));
    let host = format!("{} foo\n", "a".repeat(600));
    let (_dir, root) = project(&["a.txt"], &disk);
    let path = root.join("a.txt");
    let hosts = Recording::new();
    hosts.serve(&path, &host, DiskStamp::of(&path).unwrap().unwrap());
    let (workbench, cx) = open(cx, &root, &hosts);

    workbench.update_in(cx, |workbench, window, cx| {
        workbench.grep("foo", false, None, window, cx)
    });
    draw(cx);

    assert!(hosts.made("fs.open_read", &path), "{:?}", hosts.calls());
    let list = workbench.update(cx, |workbench, cx| workbench.quickfix_list(false, cx));
    let columns: Vec<u32> = (list.expect("a quickfix list").items.iter())
        .map(|item| item.col)
        .collect();
    assert_eq!(columns, [601]);
}

#[gpui::test]
fn a_long_todo_is_read_again_from_the_hosts_file(cx: &mut TestAppContext) {
    // Past the preview, so the line is read again for its text.
    let disk = format!("{} TODO: on disk\n", "x".repeat(600));
    let host = format!("{} TODO: hosted\n", "y".repeat(600));
    let (_dir, root) = project(&["a.rs"], &disk);
    let path = root.join("a.rs");
    let hosts = Recording::new();
    hosts.serve(&path, &host, DiskStamp::of(&path).unwrap().unwrap());
    let (workbench, cx) = open(cx, &root, &hosts);

    workbench.update_in(cx, |workbench, window, cx| workbench.show_todos(window, cx));
    draw(cx);

    assert!(hosts.made("fs.open_read", &path), "{:?}", hosts.calls());
    let picker = workbench.read_with(cx, |workbench, cx| workbench.todo_picker(cx));
    let labels = picker
        .expect("the TODO picker shows")
        .read_with(cx, |picker, _| picker.delegate.labels());
    let texts: Vec<_> = labels.into_iter().map(|(_, _, text, _)| text).collect();
    assert_eq!(texts, ["hosted"]);
}

#[gpui::test]
fn quick_open_walks_again_after_the_host_fails_its_list(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["src/lib.rs"], "x\n");
    let hosts = Recording::new();
    hosts.fail_next_files(FailFiles::Now);
    let (workbench, cx) = open(cx, &root, &hosts);

    quick_open("lib", cx);
    assert_eq!(quick_open_paths(&workbench, cx), Vec::<String>::new());
    cx.simulate_keystrokes("escape");
    quick_open("lib", cx);

    assert_eq!(quick_open_walks(&workbench, cx), 2);
    assert_eq!(quick_open_paths(&workbench, cx), ["src/lib.rs"]);
}

#[gpui::test]
fn quick_open_drops_a_list_the_host_failed_part_way(cx: &mut TestAppContext) {
    let (_dir, root) = project(&["src/lib.rs", "src/main.rs"], "x\n");
    let hosts = Recording::new();
    hosts.fail_next_files(FailFiles::AfterBatch(vec![PathBuf::from("src/lib.rs")]));
    let (workbench, cx) = open(cx, &root, &hosts);

    quick_open("src", cx);
    // Not taken for the project's files.
    assert_eq!(quick_open_paths(&workbench, cx), Vec::<String>::new());
    cx.simulate_keystrokes("escape");
    quick_open("src", cx);

    assert_eq!(quick_open_walks(&workbench, cx), 2);
    let mut found = quick_open_paths(&workbench, cx);
    found.sort();
    assert_eq!(found, ["src/lib.rs", "src/main.rs"]);
}

/// A file list that sends nothing until it's cancelled, as a host waiting
/// on a slow disk would; `started` hears each list begin.
struct Waiting {
    started: Mutex<mpsc::Sender<()>>,
}

impl SearchHost for Waiting {
    fn search(
        &self,
        _: &Path,
        _: &SearchQuery,
        _: &SearchOptions,
        _: &SearchFilter,
    ) -> SearchStream {
        unreachable!("only lists")
    }

    fn files(&self, _: &Path, _: &SearchFilter) -> FilesStream {
        let (sender, stream) = Stream::channel(0);
        std::thread::spawn(move || {
            while !sender.is_cancelled() {
                std::thread::yield_now();
            }
            sender.end(Ok(FilesSummary { complete: false }));
        });
        self.started.lock().unwrap().send(()).unwrap();
        stream
    }
}

#[test]
fn a_cancelled_walk_stops_the_list_it_waits_on() {
    use crate::quick_open::{WalkCancel, walk_files};
    let (started, list_began) = mpsc::channel();
    let host = Arc::new(Waiting {
        started: Mutex::new(started),
    });
    let cancel = Arc::new(WalkCancel::default());
    let walk = std::thread::spawn({
        let (host, cancel) = (host.clone(), cancel.clone());
        move || walk_files(&*host, Path::new("/root"), &cancel, |_| {})
    });
    list_began.recv().unwrap();

    cancel.cancel();

    assert!(!walk.join().unwrap(), "cancelled, so not complete");
}

#[test]
fn a_walk_cancelled_before_its_list_begins_stops_it_at_once() {
    use crate::quick_open::{WalkCancel, walk_files};
    let (started, _list_began) = mpsc::channel();
    let host = Waiting {
        started: Mutex::new(started),
    };
    let cancel = WalkCancel::default();
    cancel.cancel();

    assert!(!walk_files(&host, Path::new("/root"), &cancel, |_| {}));
}
