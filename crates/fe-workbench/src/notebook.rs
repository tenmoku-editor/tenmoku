//! Notebook cells in a plain `.py` file, in its editors: a header above
//! each `# %%` marker with Run Cell and Run Below and the cell's state, the
//! cell's output under it, and the `notebook.*` commands that run cells in
//! the file's kernel. The cells are [`crate::notebook_cells`]', the kernel
//! [`crate::notebook_kernel`]'s. Nothing here writes to the buffer, but
//! Run Cell and Advance at the last cell, which adds a `# %%` cell as VS
//! Code does; outputs aren't saved.
//!
//! - **The gate.** An editor whose language is Python, whose text has a
//!   cell marker, with `editor.notebook_cells` on. Its editor gets the
//!   header lenses, the output blocks and the `notebook` key context flag
//!   ([`FLAG`]), which the `notebook.*` commands and their keys
//!   (`shift-enter`, `ctrl-enter`) need; no other editor has any of them,
//!   nor a kernel.
//! - **Following the text.** Each cell is known by an anchor at its marker
//!   line's start, so its header and output move with edits above it at
//!   once; the cells are parsed again [`DELAY`] after the last edit, as the
//!   Markdown preview renders. A cell whose marker line went is dropped,
//!   its output with it; one whose code changed since its run says Stale
//!   and keeps its output.
//! - **Headers** are lens rows ([`Headers`]): `Run Cell · Run Below`, then
//!   `Queued`, `Running…`, the last run's duration or `Failed`, then
//!   `Stale`, and `Show all` while the output is cut at
//!   [`MAX_OUTPUT_ROWS`]. A markdown cell has none. In a folder that isn't
//!   trusted (the file's own, or where its kernel would run) the header is
//!   `Trust this folder to run cells`, which asks whether to trust that
//!   folder (`notebook.trust_folder`); an untitled buffer's shows its items
//!   unclickable and `Save the file to run cells`.
//! - **Outputs** are host blocks of text rows ([`HostBlockKind::Lines`])
//!   after the cell's last row, before the next cell's header: stdout on
//!   the plain band, stderr on the warning tint, an error, `ename: evalue`
//!   then its traceback, on the error tint, a block per run of one tint.
//!   Their ids are the cell's, so a refresh replaces them in place, and the
//!   editor's other blocks (a peek's) are kept. Stream text merges into
//!   lines, a `\r` starting its line again as a terminal's progress bar
//!   does, ANSI escapes dropped; a result is `Out: <repr>`. A click on a
//!   traceback row naming this file's line (`File "<path>", line N`) goes
//!   there ([`click`]). A rerun replaces a cell's output as it starts.
//! - **Images** ([`crate::notebook_images`]) sit among the text rows in
//!   the order they came: a [`HostBlockKind::Reserve`] block each, which the
//!   pane draws the picture over, or a text row where one can't be shown.
//!   They go with the output they belong to, a restart's included.
//! - **Documents and kernels.** A buffer's cells and outputs are its own
//!   (a split shares them; a file open in two windows has a buffer in each);
//!   the kernel is the file's, shared by all its documents.
//! - **The kernel.** One a file, started at its first run, in the root (or
//!   the file's folder outside it) if that's trusted, with the project's
//!   Python ([`notebook_kernel::interpreter`]). It stops when its file's
//!   last gated editor closes, at Restart Kernel (outputs kept, marked
//!   stale; the next run starts another) and as the app quits. The hub
//!   keeps the queue and gives the kernel one cell at a time; a cell that
//!   fails stops the rest of its command's cells, as a notebook's Run All
//!   does. A kernel that dies says so in one toast, however many cells it
//!   fails; a run asked for while it is dying waits for the next one. A
//!   kernel whose folder, or whose file's, stops being trusted stops.
//!   The status bar says `Kernel: idle`, `busy` or `dead` while a gated
//!   editor whose file has one is active.
//! - **Accessibility.** Header items are lens rows, which assistive
//!   technology reaches as every lens's; each output row in view is a Label
//!   with its text, as every host text block's line is (fe-gpui's
//!   `view/lens_targets.rs`).

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use fe_buffer::{Anchor, BufferId, BufferSnapshot, Version};
use fe_command::{Invocation, Value};
use fe_editor::decorations::Tint;
use fe_gpui::{EditorView, HostBlock, HostBlockKind, Lens, LensItem, LensProvider};
use fe_host::ProcessHost;
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, Focusable as _, Global, Pixels, Point,
    SharedString, Subscription, Task, WeakEntity, Window,
};
use kiln_l10n::{tr, verbatim};
use kiln_shell::StatusSide;

use crate::{
    Workbench,
    notebook_cells::{self, CellKind},
    notebook_images::{self as images, Admitted, Calibration, Look, OutImage, Why},
    notebook_kernel::{self, CellId, Failure, Kernel, KernelEvent, KernelSpec, StreamName},
    pane::{Pane, Tab},
    trust::TrustKeys,
    workbench::toast::{self, Toast},
    workbench_commands::markdown_preview,
};

/// The key context flag of a gated editor.
pub(crate) const FLAG: &str = "notebook";

/// The most output rows a cell shows until its header's Show all.
pub(crate) const MAX_OUTPUT_ROWS: usize = 30;

/// How long the text holds still before the cells are parsed again.
const DELAY: Duration = markdown_preview::DELAY;

/// The output blocks' ids: this, with a cell's key above [`SEGMENT_BITS`]
/// bits holding the block's place among the cell's. Above every other
/// host's.
const IDS: u64 = 0x6e62 << 48;
/// A block for each run of one tint: a cell's output (a megabyte at most, a
/// run) has fewer runs than this many bits count.
const SEGMENT_BITS: u32 = 24;

/// The status bar's item, and where it sits: just left of the language
/// server's.
const STATUS_ITEM: &str = "notebook.kernel";
const STATUS_PRIORITY: i32 = -1;

const RUN_CELL: &str = "notebook.run_cell";
const RUN_BELOW: &str = "notebook.run_below";
const SHOW_ALL: &str = "notebook.show_all_output";
const TRUST: &str = "notebook.trust_folder";

/// What a `notebook.*` command does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotebookOp {
    RunCell,
    RunCellAndAdvance,
    RunBelow,
    RunAll,
    Interrupt,
    RestartKernel,
    ClearOutputs,
    ClearCellOutput,
    ShowAllOutput,
}

impl Workbench {
    /// Does `op` in the active editor, for the cell at `row` (a header's
    /// click gives it) or else the caret's, if the editor is gated.
    pub(crate) fn notebook(&mut self, op: NotebookOp, row: Option<u32>, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx).cloned() else {
            return;
        };
        let root = self.root().map(Path::to_owned);
        // The window's effective setting, a project's value included, once
        // its settings have reloaded; until then the app's.
        let environment = match self.pane().read(cx).python_environment() {
            Some(environment) => environment.map(str::to_owned),
            None => (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
                .and_then(|global| global.settings().lsp.python_environment.clone()),
        };
        let python = Python {
            environment,
            host: self.hosts.process.clone(),
            trust: self.trust_keys(),
        };
        let hub = hub(cx);
        hub.update(cx, |hub, cx| {
            let place = Place { root, python };
            hub.command(op, row, &editor, place, cx);
        });
    }
}

impl Workbench {
    /// `notebook.trust_folder`: asks, as a folder opened for the first time
    /// is asked about, whether to trust the folder that keeps the active
    /// editor's file from running, the file's own if it isn't trusted: so a
    /// folder under a trusted root that is itself untrusted, or a file
    /// outside the root, is the one asked about, never the root in its
    /// place.
    pub(crate) fn notebook_trust_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        let Some(path) = editor.read(cx).model().path().map(Path::to_owned) else {
            return;
        };
        // The folder on the window's machine: a remote window's on its host.
        let keys = self.trust_keys();
        let decisions = keys.decisions(cx);
        let fs = keys.is_remote().then(|| self.hosts.fs.clone());
        let blocking = cx.background_spawn(async move {
            let parent = path.parent()?;
            let folder = match fs {
                Some(fs) => fs.canonicalize(parent).ok()?,
                None => dunce::canonicalize(parent).ok()?,
            };
            (decisions(&folder) != Some(true)).then_some(folder)
        });
        cx.spawn_in(window, async move |_, cx| {
            let Some(key) = blocking.await.and_then(|folder| keys.key(&folder)) else {
                return;
            };
            let answer = cx.update(|window, cx| {
                let prompt = crate::trust::prompt();
                let (question, detail) = prompt.text(&key);
                let buttons = [
                    gpui::PromptButton::ok(prompt.trust.resolve()),
                    gpui::PromptButton::cancel(prompt.dont_trust.resolve()),
                ];
                window.prompt(
                    gpui::PromptLevel::Warning,
                    &question,
                    Some(&detail),
                    &buttons,
                    cx,
                )
            });
            if let Ok(answer) = answer
                && answer.await == Ok(0)
            {
                cx.update(|_, cx| kiln_shell::trust::decide_location(&key, true, cx))
                    .ok();
            }
        })
        .detach();
    }
}

/// Where a command's runs go: the workbench's root, and the Python
/// environment its settings name.
struct Place {
    root: Option<PathBuf>,
    python: Python,
}

/// What a kernel is started with: the Python environment the settings name,
/// the window's process host, which runs it, and how the window keys its
/// folders for trust: a remote window's are its host's.
#[derive(Clone)]
struct Python {
    environment: Option<String>,
    host: Arc<dyn ProcessHost>,
    trust: TrustKeys,
}

/// Before `pane` draws: has its editors followed, gated by `on`, the
/// `editor.notebook_cells` setting, and the status bar told when its
/// active editor changed. Cheap when nothing did.
pub(crate) fn sync(pane: &Pane, on: bool, cx: &mut Context<Pane>) {
    // The same editors, watched for their `emmet` key context flag.
    crate::emmet::sync(pane, cx);
    let hub = hub(cx);
    let editors: Vec<Entity<EditorView>> = pane
        .tabs()
        .iter()
        .filter_map(Tab::editor)
        .cloned()
        .collect();
    let active = pane.active_editor().map(Entity::entity_id);
    let id = cx.entity_id();
    if !hub.read(cx).needs_sync(id, &editors, on, active) {
        return;
    }
    cx.defer(move |cx| hub.update(cx, |hub, cx| hub.sync(id, editors, on, active, cx)));
}

/// The image block `id` of `editor`, for the pane's layer.
pub(crate) fn image(editor: EntityId, id: u64, cx: &App) -> Option<images::Shown> {
    cx.try_global::<HubGlobal>()?.0.read(cx).image(editor, id)
}

/// The image layer measured `editor`'s line height and width.
pub(crate) fn calibrate(editor: &Entity<EditorView>, calibration: Calibration, cx: &mut App) {
    let Some(hub) = cx.try_global::<HubGlobal>().map(|hub| hub.0.clone()) else {
        return;
    };
    hub.update(cx, |hub, cx| {
        hub.calibrate(editor.entity_id(), calibration, cx)
    });
}

/// A press at `position` in `editor`: on an output row naming a line of
/// the editor's file, the caret goes to that line, and true. False
/// elsewhere, which the editor takes as it would.
pub(crate) fn click(
    editor: &Entity<EditorView>,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if images::copy(editor, position, cx) {
        return true;
    }
    let Some((id, line)) = editor.read(cx).host_line_at(position) else {
        return false;
    };
    let Some(hub) = cx.try_global::<HubGlobal>().map(|hub| hub.0.clone()) else {
        return false;
    };
    let Some(row) = hub.read(cx).target(editor.entity_id(), id, line) else {
        return false;
    };
    editor.update(cx, |editor, cx| {
        let offset = editor.model().text().row_start(row);
        editor.select_and_reveal(offset..offset, cx);
    });
    window.focus(&editor.focus_handle(cx), cx);
    true
}

/// The app's notebooks, made at the first pane's draw.
struct HubGlobal(Entity<Hub>);

impl Global for HubGlobal {}

fn hub(cx: &mut App) -> Entity<Hub> {
    if let Some(hub) = cx.try_global::<HubGlobal>() {
        return hub.0.clone();
    }
    let hub = cx.new(Hub::new);
    cx.set_global(HubGlobal(hub.clone()));
    hub
}

/// What a document's cells are known by: its buffer. Editors on one buffer
/// (a split) share its cells and outputs; a file open in two windows has a
/// buffer, and so cells, in each, and one kernel ([`Engine`]) by its path.
type DocKey = BufferId;

/// Every followed editor, the documents gated editors show, and the
/// kernels of their files.
struct Hub {
    editors: HashMap<EntityId, Watched>,
    docs: HashMap<DocKey, Doc>,
    engines: HashMap<PathBuf, Engine>,
    /// Each pane's active editor, as last synced.
    panes: HashMap<EntityId, Option<EntityId>>,
    /// Each editor's measured line height and width, as the image layer
    /// last found them.
    calibration: HashMap<EntityId, Calibration>,
    next_key: u64,
    next_run: CellId,
    next_batch: u64,
    /// A status refresh is deferred: a command runs inside its workbench's
    /// update, which the refresh reads.
    status_due: bool,
    _hooks: [Subscription; 2],
}

/// An editor followed.
struct Watched {
    editor: WeakEntity<EditorView>,
    /// The pane whose tab it is.
    pane: EntityId,
    /// `editor.notebook_cells`, as its pane has it.
    on: bool,
    /// The document it's gated on, if it is.
    gated: Option<DocKey>,
    /// What the last look saw: its text's version, whether it's Python and
    /// its path.
    seen: Option<(Version, bool, Option<PathBuf>)>,
    /// The version its blocks are placed for.
    placed: Option<Version>,
    /// The parse waiting for the text to hold still, and the version it
    /// waits on.
    reparse: Option<(Version, Task<()>)>,
    _subscriptions: [Subscription; 2],
}

/// A buffer's cells, as its gated editors show them.
struct Doc {
    path: Option<PathBuf>,
    headers: Rc<RefCell<Headers>>,
    cells: Vec<CellState>,
}

/// A file's kernel, which runs the cells of every document of the file.
struct Engine {
    path: PathBuf,
    kernel: Option<Kernel>,
    /// Counts the kernels started, so a stopped one's events are dropped.
    generation: u64,
    status: Option<Status>,
    /// The runs waiting: the kernel is handed one at a time, the next once
    /// the last is done, so a failure stops its batch before any more run.
    queue: VecDeque<Queued>,
    /// The run the kernel has, and its batch: kept until it's done, though
    /// its cell runs again or goes meanwhile.
    running: Option<(CellId, u64)>,
    /// The runs waiting or running, by id: whose they are.
    runs: HashMap<CellId, Owner>,
    starting: Option<Task<()>>,
    events: Option<Task<()>>,
    /// The kernel's death was said, in a toast.
    told: bool,
    /// The start waiting for the dying kernel's death.
    next: Option<Next>,
    /// Where the kernel runs and the file's folder, as it was started: it
    /// runs only while both are trusted.
    /// As named, and, once it has started, as resolved (a symlink's
    /// target is decided apart from the link's folder).
    folders: Vec<PathBuf>,
    /// How the window that started it keys its folders for trust.
    trust: TrustKeys,
}

/// Whose a run is: a document's cell.
#[derive(Clone, Copy, Debug)]
struct Owner {
    doc: DocKey,
    cell: u64,
}

/// The state of a file's kernel, as the status bar says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Idle,
    Busy,
    Dead,
}

/// A cell, as the last parse found it, and its run.
struct CellState {
    key: u64,
    /// At the start of its marker line: none for the preamble.
    marker: Option<Anchor>,
    kind: CellKind,
    /// From the last parse: its marker's row and its body's rows.
    marker_row: Option<u32>,
    rows: Range<u32>,
    code: String,
    first_line: u32,
    /// The code its last run ran.
    ran: Option<String>,
    /// Stale whatever its code: the kernel restarted since.
    stale: bool,
    /// The state its header shows: of the run waiting or running, else of
    /// the last.
    run: Option<RunState>,
    /// The last run's state, while another waits: what a cancel goes back to.
    before: Option<RunState>,
    /// The run whose events it takes.
    current: Option<Current>,
    output: Output,
    show_all: bool,
}

/// A cell's run, given and not yet done.
struct Current {
    run: CellId,
    /// The code it runs, which becomes the output's once it starts.
    code: String,
    /// Whether an event of it came: the old output goes at the first.
    first: bool,
}

/// A run waiting for the kernel.
struct Queued {
    run: CellId,
    batch: u64,
    code: String,
    line: u32,
    /// Asked for while the kernel was dying: for the next one.
    after_death: bool,
}

/// A kernel start put off until a dying one's death is heard.
struct Next {
    folder: PathBuf,
    parent: PathBuf,
    python: Python,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RunState {
    Queued,
    Running(Instant),
    Done(Duration),
    Failed,
}

/// A cell's output, as lines.
#[derive(Default)]
struct Output {
    lines: Vec<OutLine>,
    /// The stream the last line still takes text of, and whether a `\r`
    /// came last on it.
    open: Option<(Kind, bool)>,
    /// An ANSI escape a stream chunk ended inside of.
    escape: String,
    /// The images of the run, each after the lines `at` says.
    images: Vec<OutImage>,
    /// How many the kernel sent, those dropped too.
    images_sent: usize,
}

struct OutLine {
    text: String,
    kind: Kind,
    /// The row of the file it names, and where it says so in the text.
    target: Option<(u32, Range<usize>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Stdout,
    Stderr,
    Result,
    Error,
}

impl Kind {
    fn tint(self) -> Tint {
        match self {
            Self::Stdout | Self::Result => Tint::Muted,
            Self::Stderr => Tint::Warning,
            Self::Error => Tint::Error,
        }
    }
}

/// A file's header lenses, which each of its gated editors has.
#[derive(Default)]
struct Headers(Vec<Header>);

struct Header {
    marker: Anchor,
    items: Vec<HeaderItem>,
}

struct HeaderItem {
    title: SharedString,
    command: Option<&'static str>,
    warning: bool,
}

impl LensProvider for Headers {
    fn lenses(&mut self, snapshot: &BufferSnapshot) -> Vec<Lens> {
        let text = snapshot.text();
        (self.0.iter())
            .filter_map(|header| {
                let row = text.offset_to_point(resolve(snapshot, &header.marker)?).row;
                let items = (header.items.iter())
                    .map(|item| LensItem {
                        title: item.title.clone(),
                        warning: item.warning,
                        invocation: item.command.map(|command| invocation(command, row)),
                    })
                    .collect();
                Some(Lens { row, items })
            })
            .collect()
    }
}

/// `command` for the cell whose marker is on `row`; Trust This Folder takes
/// no row.
fn invocation(command: &'static str, row: u32) -> Invocation {
    let invocation = Invocation::of(command).expect("the notebook commands are registered");
    if command == TRUST {
        return invocation;
    }
    invocation.args(Value::Object(
        [(verbatim!("row").to_owned(), row.into())]
            .into_iter()
            .collect(),
    ))
}

/// `anchor`'s offset in `snapshot`, unless its history is gone.
fn resolve(snapshot: &BufferSnapshot, anchor: &Anchor) -> Option<usize> {
    let version = anchor.version();
    (snapshot.oldest_version() <= version && version <= snapshot.version())
        .then(|| snapshot.resolve(anchor))
}

impl Hub {
    fn new(cx: &mut Context<Self>) -> Self {
        let trust = kiln_shell::trust::observe(cx, |hub, cx| hub.trust_changed(cx));
        let quit = cx.on_app_quit(|hub, cx| {
            let kernels: Vec<Kernel> = (hub.engines.values_mut())
                .filter_map(|engine| engine.kernel.take())
                .collect();
            cx.background_spawn(async move {
                for mut kernel in kernels {
                    kernel.shutdown();
                }
            })
        });
        Self {
            editors: HashMap::new(),
            docs: HashMap::new(),
            engines: HashMap::new(),
            panes: HashMap::new(),
            calibration: HashMap::new(),
            next_key: 1,
            next_run: 1,
            next_batch: 1,
            status_due: false,
            _hooks: [trust, quit],
        }
    }

    /// A trust decision changed: a kernel whose folder, or whose file's, is
    /// no longer trusted stops, its waiting runs cancelled; the headers say
    /// what may run now.
    fn trust_changed(&mut self, cx: &mut Context<Self>) {
        let revoked: Vec<PathBuf> = (self.engines.values())
            .filter(|engine| !engine.still_trusted(cx))
            .map(|engine| engine.path.clone())
            .collect();
        for path in revoked {
            self.revoke(&path, cx);
        }
        let keys: Vec<DocKey> = self.docs.keys().copied().collect();
        for key in keys {
            self.refresh(key, cx);
        }
    }

    fn needs_sync(
        &self,
        pane: EntityId,
        editors: &[Entity<EditorView>],
        on: bool,
        active: Option<EntityId>,
    ) -> bool {
        self.panes.get(&pane) != Some(&active)
            || (editors.iter()).any(|editor| {
                (self.editors.get(&editor.entity_id()))
                    .is_none_or(|watched| watched.on != on || watched.pane != pane)
            })
            || (self.editors.iter()).any(|(id, watched)| {
                watched.pane == pane && !editors.iter().any(|editor| editor.entity_id() == *id)
            })
    }

    fn sync(
        &mut self,
        pane: EntityId,
        editors: Vec<Entity<EditorView>>,
        on: bool,
        active: Option<EntityId>,
        cx: &mut Context<Self>,
    ) {
        let moved = self.panes.insert(pane, active) != Some(active);
        // A tab the pane let go of (closed, though the editor may be kept to
        // reopen) takes its outputs, and their pictures, with it.
        let gone: Vec<EntityId> = (self.editors.iter())
            .filter(|(id, watched)| {
                watched.pane == pane && !editors.iter().any(|editor| editor.entity_id() == **id)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.forget(id, cx);
        }
        for editor in editors {
            let id = editor.entity_id();
            match self.editors.get_mut(&id) {
                Some(watched) if watched.on == on && watched.pane == pane => continue,
                Some(watched) => {
                    watched.on = on;
                    watched.pane = pane;
                }
                None => {
                    let observed = cx.observe(&editor, |hub, editor, cx| {
                        hub.editor_changed(editor.entity_id(), cx)
                    });
                    let released = cx.observe_release(&editor, move |hub, _, cx| {
                        hub.forget(id, cx);
                    });
                    let watched = Watched {
                        editor: editor.downgrade(),
                        pane,
                        on,
                        gated: None,
                        seen: None,
                        placed: None,
                        reparse: None,
                        _subscriptions: [observed, released],
                    };
                    self.editors.insert(id, watched);
                }
            }
            self.look(id, cx);
        }
        if moved {
            self.refresh_status(cx);
        }
    }

    /// The editor notified: blocks follow an edit at once, and the cells
    /// are parsed again once the text holds still, or at once if its
    /// language or path changed.
    fn editor_changed(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let Some(watched) = self.editors.get_mut(&id) else {
            return;
        };
        let Some(editor) = watched.editor.upgrade() else {
            return;
        };
        let (version, python, path) = facts(&editor, cx);
        let Some((seen, was_python, was_path)) = watched.seen.clone() else {
            return self.look(id, cx);
        };
        if python != was_python || path != was_path {
            return self.look(id, cx);
        }
        // Not again for the version waited for: the editor notifies on
        // every caret blink, which mustn't put the parse off.
        let waited = watched.reparse.as_ref().map(|(version, _)| *version);
        if version == seen || waited == Some(version) {
            return;
        }
        if let Some(key) = watched.gated {
            self.place(key, cx);
        }
        let watched = self.editors.get_mut(&id).expect("just found");
        watched.reparse = Some((
            version,
            cx.spawn(async move |hub, cx| {
                cx.background_executor().timer(DELAY).await;
                hub.update(cx, |hub, cx| hub.look(id, cx)).ok();
            }),
        ));
    }

    /// Parses the editor's cells now and gates it, or not, by them.
    fn look(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let Some(watched) = self.editors.get_mut(&id) else {
            return;
        };
        watched.reparse = None;
        let Some(editor) = watched.editor.upgrade() else {
            return self.forget(id, cx);
        };
        let (version, python, path) = facts(&editor, cx);
        watched.seen = Some((version, python, path.clone()));
        let snapshot = editor.read(cx).model().snapshot().clone();
        let cells = match watched.on && python {
            true => notebook_cells::parse_cells(&snapshot.text().to_string()),
            false => Vec::new(),
        };
        if cells.is_empty() {
            return self.ungate(id, cx);
        }
        let key = editor.read(cx).model().buffer().id();
        if watched.gated != Some(key) {
            self.ungate(id, cx);
            let doc = (self.docs.entry(key)).or_insert_with(|| Doc::new(path.clone()));
            let headers: Rc<RefCell<dyn LensProvider>> = doc.headers.clone();
            editor.update(cx, |editor, cx| {
                editor.add_lens_provider(headers);
                editor.set_key_context_flag(FLAG, true, cx);
            });
            let watched = self.editors.get_mut(&id).expect("just found");
            watched.gated = Some(key);
        }
        // Saved under another name: its runs were the old file's kernel's.
        if self.docs.get(&key).is_some_and(|doc| doc.path != path) {
            self.detach(key, cx);
            if let Some(doc) = self.docs.get_mut(&key) {
                doc.path = path.clone();
            }
            self.prune_engines(cx);
        }
        let text = snapshot.text().to_string();
        let doc = self.docs.get_mut(&key).expect("gated on it");
        let dropped = doc.update_cells(&cells, &snapshot, &text, &mut self.next_key);
        if let Some(engine) = path.as_ref().and_then(|path| self.engines.get_mut(path)) {
            for run in dropped {
                engine.runs.remove(&run);
                engine.queue.retain(|queued| queued.run != run);
            }
        }
        self.refresh(key, cx);
    }

    /// Takes `key`'s runs back from its file's kernel: those waiting are
    /// cancelled, one running goes on with its events no longer the cell's.
    fn detach(&mut self, key: DocKey, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.get_mut(&key) else {
            return;
        };
        let engine = (doc.path.as_ref()).and_then(|path| self.engines.get_mut(path));
        let mut runs = Vec::new();
        for cell in &mut doc.cells {
            if let Some(current) = cell.current.take() {
                cell.run = cell.before;
                runs.push(current.run);
            }
        }
        if let Some(engine) = engine {
            for run in runs {
                engine.runs.remove(&run);
                engine.queue.retain(|queued| queued.run != run);
            }
        }
        self.refresh_status(cx);
    }

    /// Stops the kernels of files no document shows any more.
    fn prune_engines(&mut self, cx: &mut Context<Self>) {
        let docs = &self.docs;
        self.engines.retain(|path, _| {
            (docs.values()).any(|doc| doc.path.as_deref() == Some(path.as_path()))
        });
        self.refresh_status(cx);
    }

    /// Takes the editor's headers, blocks and flag away, if it had them;
    /// a document no gated editor shows goes, and a file's kernel when the
    /// last of its documents does.
    fn ungate(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let Some(watched) = self.editors.get_mut(&id) else {
            return;
        };
        let Some(key) = watched.gated.take() else {
            return;
        };
        watched.placed = None;
        if let (Some(editor), Some(doc)) = (watched.editor.upgrade(), self.docs.get(&key)) {
            let headers: Rc<RefCell<dyn LensProvider>> = doc.headers.clone();
            editor.update(cx, |editor, cx| {
                editor.remove_lens_provider(&headers);
                editor.set_key_context_flag(FLAG, false, cx);
                set_ours(editor, Vec::new(), cx);
            });
        }
        if !(self.editors.values()).any(|watched| watched.gated == Some(key)) {
            self.detach(key, cx);
            self.docs.remove(&key);
            self.prune_engines(cx);
        }
        images::release(cx);
        self.refresh_status(cx);
    }

    /// The editor closed.
    fn forget(&mut self, id: EntityId, cx: &mut Context<Self>) {
        self.ungate(id, cx);
        self.editors.remove(&id);
        self.calibration.remove(&id);
        images::release(cx);
    }

    /// How the window showing `key`'s document keys its folders for trust:
    /// that of the window with a pane gated on it, this machine's if none.
    fn trust_of_doc(&self, key: DocKey, cx: &App) -> TrustKeys {
        let panes: Vec<EntityId> = (self.editors.values())
            .filter(|watched| watched.gated == Some(key))
            .map(|watched| watched.pane)
            .collect();
        (cx.windows().into_iter())
            .filter_map(|window| window.downcast::<Workbench>())
            .filter_map(|window| window.read(cx).ok())
            .find(|workbench| {
                (workbench.panes(cx).iter()).any(|pane| panes.contains(&pane.entity_id()))
            })
            .map_or_else(TrustKeys::local, Workbench::trust_keys)
    }

    /// The gated editors on `key`.
    fn editors_of(&self, key: DocKey) -> Vec<Entity<EditorView>> {
        (self.editors.values())
            .filter(|watched| watched.gated == Some(key))
            .filter_map(|watched| watched.editor.upgrade())
            .collect()
    }

    /// Shows `key`'s cells as they are now: headers, blocks and status.
    fn refresh(&mut self, key: DocKey, cx: &mut Context<Self>) {
        images::release(cx);
        let Some(doc) = self.docs.get(&key) else {
            return;
        };
        let keys = self.trust_of_doc(key, cx);
        let trusted = (doc.path.as_deref())
            .and_then(Path::parent)
            .is_some_and(|folder| keys.decided(folder, cx) == Some(true));
        let headers = doc.headers(trusted);
        *doc.headers.borrow_mut() = Headers(headers);
        for editor in self.editors_of(key) {
            editor.update(cx, |_, cx| cx.notify());
        }
        for watched in self.editors.values_mut() {
            if watched.gated == Some(key) {
                watched.placed = None;
            }
        }
        self.place(key, cx);
        self.refresh_status(cx);
    }

    /// Shows the cells of every document of the file at `path`.
    fn refresh_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let keys: Vec<DocKey> = (self.docs.iter())
            .filter(|(_, doc)| doc.path.as_deref() == Some(path))
            .map(|(key, _)| *key)
            .collect();
        for key in keys {
            self.refresh(key, cx);
        }
    }

    /// Places `key`'s output blocks in its editors, after each cell's rows
    /// as they are now.
    fn place(&mut self, key: DocKey, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.get(&key) else {
            return;
        };
        for watched in self.editors.values_mut() {
            if watched.gated != Some(key) {
                continue;
            }
            let Some(editor) = watched.editor.upgrade() else {
                continue;
            };
            let snapshot = editor.read(cx).model().snapshot().clone();
            if watched.placed == Some(snapshot.version()) {
                continue;
            }
            watched.placed = Some(snapshot.version());
            let calibration = (self.calibration.get(&watched.editor.entity_id())).copied();
            let blocks = doc.blocks(&snapshot, calibration.unwrap_or_default());
            editor.update(cx, |editor, cx| set_ours(editor, blocks, cx));
        }
    }

    /// The row an output line names: line `line` of block `id` in editor
    /// `editor`.
    fn target(&self, editor: EntityId, id: u64, line: u32) -> Option<u32> {
        let key = self.editors.get(&editor)?.gated?;
        let doc = self.docs.get(&key)?;
        if !is_ours(id) {
            return None;
        }
        let (cell, segment) = ((id - IDS) >> SEGMENT_BITS, id & ((1 << SEGMENT_BITS) - 1));
        let cell = doc.cells.iter().find(|state| state.key == cell)?;
        match cell.layout().get(segment as usize)? {
            Piece::Text { lines, .. } => {
                let at = lines.start + line as usize;
                let line = cell.output.lines.get(..lines.end)?.get(at)?;
                line.target.as_ref().map(|(row, _)| *row)
            }
            Piece::Image(_) => None,
        }
    }

    /// The image block `id` of editor `editor` shows.
    fn image(&self, editor: EntityId, id: u64) -> Option<images::Shown> {
        let key = self.editors.get(&editor)?.gated?;
        let doc = self.docs.get(&key)?;
        if !is_ours(id) {
            return None;
        }
        let (cell, segment) = ((id - IDS) >> SEGMENT_BITS, id & ((1 << SEGMENT_BITS) - 1));
        let cell = doc.cells.iter().find(|state| state.key == cell)?;
        match cell.layout().get(segment as usize)? {
            Piece::Image(ix) => Some(cell.output.images.get(*ix)?.shown()),
            Piece::Text { .. } => None,
        }
    }

    /// Takes `calibration` as `editor`'s, placing its blocks again if it
    /// changed what they measure.
    fn calibrate(&mut self, editor: EntityId, calibration: Calibration, cx: &mut Context<Self>) {
        let old = self.calibration.insert(editor, calibration);
        if old.is_some_and(|old| !old.differs(&calibration)) {
            return;
        }
        let Some(watched) = self.editors.get_mut(&editor) else {
            return;
        };
        watched.placed = None;
        if let Some(key) = watched.gated {
            self.place(key, cx);
        }
    }

    /// Image `id` was decoded, or couldn't be.
    fn decoded(&mut self, id: u64, image: Option<Arc<gpui::RenderImage>>, cx: &mut Context<Self>) {
        let found = self.docs.iter_mut().find_map(|(key, doc)| {
            (doc.cells.iter_mut())
                .flat_map(|cell| cell.output.images.iter_mut())
                .find(|image| image.id == id)
                .map(|found| (*key, found))
        });
        if let Some((key, found)) = found {
            found.decoded(image);
            self.refresh(key, cx);
        }
    }

    /// Sets each known workbench's status item for its active editor's
    /// kernel, or takes it away.
    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.status_due, true) {
            return;
        }
        let hub = cx.entity();
        cx.defer(move |cx| {
            hub.update(cx, |hub, cx| {
                hub.status_due = false;
                hub.show_status(cx);
            })
        });
    }

    /// What [`Self::refresh_status`] does, once its caller is done.
    fn show_status(&mut self, cx: &mut Context<Self>) {
        let windows: Vec<_> = (cx.windows().into_iter())
            .filter_map(|window| window.downcast::<Workbench>())
            .collect();
        for window in windows {
            let Ok((active, bar)) = window.read(cx).map(|workbench| {
                let active = workbench.active_editor(cx).map(Entity::entity_id);
                (active, workbench.status_bar().clone())
            }) else {
                continue;
            };
            let status = (active.and_then(|id| self.editors.get(&id)))
                .and_then(|watched| watched.gated)
                .and_then(|key| self.docs.get(&key)?.path.as_ref())
                .and_then(|path| self.engines.get(path))
                .and_then(|engine| engine.status);
            bar.update(cx, |bar, cx| match status {
                Some(status) => {
                    let text = match status {
                        Status::Idle => tr!("workbench-lens-notebook-kernel-idle"),
                        Status::Busy => tr!("workbench-lens-notebook-kernel-busy"),
                        Status::Dead => tr!("workbench-lens-notebook-kernel-dead"),
                    };
                    let item = kiln_shell::StatusItem::new(
                        STATUS_ITEM,
                        StatusSide::Right,
                        STATUS_PRIORITY,
                        text,
                    );
                    bar.set_item(item, cx);
                }
                None => bar.remove_item(STATUS_ITEM, cx),
            });
        }
    }

    /// Runs `op` in `editor`, for the cell at `row` or the caret's.
    fn command(
        &mut self,
        op: NotebookOp,
        row: Option<u32>,
        editor: &Entity<EditorView>,
        place: Place,
        cx: &mut Context<Self>,
    ) {
        let Place { root, python } = place;
        let id = editor.entity_id();
        if !self.editors.contains_key(&id) {
            return;
        }
        // A kernel would start from a script written on this machine, its
        // folders resolved here, and engines are this machine's, by path,
        // so a window on another host would reach a local one's: no kernel
        // op works in a remote window until kernels start on the host (D §
        // 9, docs/decisions/j8wvgszah0-remote-development.md).
        let kernel = !matches!(
            op,
            NotebookOp::ClearOutputs | NotebookOp::ClearCellOutput | NotebookOp::ShowAllOutput
        );
        if kernel && python.trust.is_remote() {
            let refused = Toast::warning(tr!("workbench-extensions-trust-remote-kernels"));
            return toast::show(cx, refused);
        }
        // The cells as the text is now, not as it was a moment ago.
        self.look(id, cx);
        let Some(key) = self.editors.get(&id).and_then(|watched| watched.gated) else {
            return;
        };
        let row = row.unwrap_or_else(|| {
            let model = editor.read(cx).model();
            model
                .text()
                .offset_to_point(model.primary_selection().head())
                .row
        });
        let Some(doc) = self.docs.get_mut(&key) else {
            return;
        };
        let at = (doc.cells.iter())
            .position(|cell| cell.marker_row == Some(row) || cell.rows.contains(&row));
        // Past the last row of a file ending in a line break: the last cell.
        let at = at.or_else(|| doc.cells.len().checked_sub(1));
        let Some(at) = at else {
            return;
        };
        let (end, path) = (doc.cells.len(), doc.path.clone());
        match op {
            NotebookOp::RunCell => {
                self.run(key, at..at + 1, root, python, cx);
            }
            NotebookOp::RunCellAndAdvance => {
                // A run refused moves nothing, nor adds a cell.
                if self.run(key, at..at + 1, root, python, cx) {
                    self.advance(key, at, editor, cx);
                }
            }
            NotebookOp::RunBelow => {
                self.run(key, at..end, root, python, cx);
            }
            NotebookOp::RunAll => {
                self.run(key, 0..end, root, python, cx);
            }
            NotebookOp::Interrupt => {
                let engine = path.as_ref().and_then(|path| self.engines.get(path));
                if let Some(kernel) = engine.and_then(|engine| engine.kernel.as_ref()) {
                    kernel.interrupt(false);
                }
            }
            NotebookOp::RestartKernel => {
                if let Some(path) = &path {
                    self.restart(path, cx);
                }
            }
            NotebookOp::ClearOutputs => {
                // The file's, in every document of it.
                for doc in self.docs.values_mut() {
                    let same = match &path {
                        Some(path) => doc.path.as_ref() == Some(path),
                        None => false,
                    };
                    if same {
                        doc.cells.iter_mut().for_each(CellState::clear);
                    }
                }
                if let Some(doc) = self.docs.get_mut(&key) {
                    doc.cells.iter_mut().for_each(CellState::clear);
                }
                if let Some(path) = &path {
                    self.refresh_path(path, cx);
                }
            }
            NotebookOp::ClearCellOutput => doc.cells[at].clear(),
            NotebookOp::ShowAllOutput => doc.cells[at].show_all = true,
        }
        self.refresh(key, cx);
    }

    /// Runs `key`'s code cells in `cells`, in order, as one batch, starting
    /// its file's kernel if it has none: in `root` if the file is under it
    /// and that's trusted, else in the file's folder, and only if the file's
    /// folder is trusted. Whether it took them: false, and a toast saying
    /// why, for an untitled file or a folder that isn't trusted.
    fn run(
        &mut self,
        key: DocKey,
        cells: Range<usize>,
        root: Option<PathBuf>,
        python: Python,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(doc) = self.docs.get_mut(&key) else {
            return false;
        };
        let Some(path) = doc.path.clone() else {
            toast::show(cx, Toast::info(tr!("workbench-lens-notebook-save")));
            return false;
        };
        let parent = path.parent().map_or_else(PathBuf::new, Path::to_owned);
        // The file's own folder decides, as its header does (a folder under a
        // trusted root can be untrusted itself, and one under an untrusted
        // root trusted); the kernel runs in the root only if that's trusted
        // too.
        let keys = python.trust.clone();
        let trusted = |folder: &Path| keys.decided(folder, cx) == Some(true);
        let folder = match root {
            Some(root) if path.starts_with(&root) && trusted(&root) => root,
            _ => parent.clone(),
        };
        if !trusted(&parent) {
            // No button: the file's header asks about its own folder, and a
            // toast's button would act on whichever editor is active then.
            toast::show(cx, Toast::warning(tr!("workbench-lens-notebook-trust")));
            return false;
        }
        let engine =
            (self.engines.entry(path.clone())).or_insert_with(|| Engine::new(path.clone()));
        // A kernel dying whose death isn't heard yet: its runs fail with it,
        // and these wait for the next one.
        let after_death = (engine.kernel.as_ref()).is_some_and(|kernel| !kernel.is_alive());
        let batch = self.next_batch;
        self.next_batch += 1;
        let mut any = false;
        for ix in cells {
            if doc.cells[ix].kind != CellKind::Code {
                continue;
            }
            let run = self.next_run;
            self.next_run += 1;
            let cell = &mut doc.cells[ix];
            if let Some(current) = cell.current.take() {
                cell.run = cell.before;
                engine.runs.remove(&current.run);
                engine.queue.retain(|queued| queued.run != current.run);
            }
            cell.before = cell.run;
            cell.run = Some(RunState::Queued);
            cell.current = Some(Current {
                run,
                code: cell.code.clone(),
                first: false,
            });
            let owner = Owner {
                doc: key,
                cell: cell.key,
            };
            engine.runs.insert(run, owner);
            engine.queue.push_back(Queued {
                run,
                batch,
                code: cell.code.clone(),
                line: cell.first_line,
                after_death,
            });
            any = true;
        }
        if any {
            self.dispatch(&path, cx);
            self.start(&path, folder, parent, python, cx);
        }
        true
    }

    /// Hands `path`'s kernel its next run, if its folders are still trusted;
    /// else stops it.
    fn dispatch(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(engine) = self.engines.get_mut(path) else {
            return;
        };
        if !engine.still_trusted(cx) {
            return self.revoke(path, cx);
        }
        engine.dispatch();
    }

    /// Stops `path`'s kernel, which runs where it's no longer trusted: its
    /// running run and its waiting ones fail, with one toast. The next run
    /// starts another, where it may run then.
    fn revoke(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(engine) = self.engines.get_mut(path) else {
            return;
        };
        if let Some(mut kernel) = engine.kernel.take() {
            cx.background_spawn(async move { kernel.shutdown() })
                .detach();
        }
        engine.generation += 1;
        engine.events = None;
        engine.starting = None;
        engine.status = None;
        engine.next = None;
        engine.folders.clear();
        engine.running = None;
        for (run, owner) in std::mem::take(&mut engine.runs) {
            let Some(cell) = cell_of(&mut self.docs, owner) else {
                continue;
            };
            if cell
                .current
                .as_ref()
                .is_some_and(|current| current.run == run)
            {
                cell.current = None;
                cell.run = Some(RunState::Failed);
            }
        }
        engine.queue.clear();
        let path = path.to_owned();
        self.refresh_path(&path, cx);
        toast::show(
            cx,
            Toast::warning(tr!(
                "workbench-lens-notebook-revoked",
                file = file_name(Some(&path))
            )),
        );
    }

    /// Stops `path`'s kernel, its outputs kept but stale: the next run
    /// starts another, with a namespace of its own.
    fn restart(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(engine) = self.engines.get_mut(path) else {
            return;
        };
        if let Some(mut kernel) = engine.kernel.take() {
            cx.background_spawn(async move { kernel.shutdown() })
                .detach();
        }
        engine.generation += 1;
        engine.events = None;
        engine.starting = None;
        engine.status = None;
        engine.queue.clear();
        engine.running = None;
        engine.next = None;
        engine.folders.clear();
        engine.runs.clear();
        for doc in self.docs.values_mut() {
            if doc.path.as_deref() != Some(path) {
                continue;
            }
            for state in &mut doc.cells {
                if state.current.take().is_some() {
                    state.run = state.before;
                }
                if state.ran.is_some() || !state.output.lines.is_empty() {
                    state.stale = true;
                }
                state.output.restarted();
            }
        }
        images::release(cx);
        let path = path.to_owned();
        self.refresh_path(&path, cx);
    }

    /// Starts `path`'s kernel in `folder`, unless one runs or is starting.
    /// One dying, whose death isn't heard yet, is replaced only once it is,
    /// when its own cells have failed.
    fn start(
        &mut self,
        path: &Path,
        folder: PathBuf,
        parent: PathBuf,
        python: Python,
        cx: &mut Context<Self>,
    ) {
        let Some(engine) = self.engines.get_mut(path) else {
            return;
        };
        let alive = engine.kernel.as_ref().is_some_and(Kernel::is_alive);
        if alive || engine.starting.is_some() {
            return;
        }
        if engine.kernel.is_some() {
            engine.next = Some(Next {
                folder,
                parent,
                python,
            });
            return;
        }
        engine.events = None;
        engine.generation += 1;
        engine.told = false;
        engine.status = Some(Status::Idle);
        engine.folders = vec![folder.clone(), parent.clone()];
        let generation = engine.generation;
        engine.trust = python.trust.clone();
        let decisions = python.trust.decisions(cx);
        let file = path.to_owned();
        let started = cx.background_spawn(async move {
            // The file's folder as well as where the kernel runs, both
            // resolved.
            let refused = |refused: crate::run_process::Refused| refused.message().to_owned();
            let parent =
                notebook_kernel::TrustedFolder::check(&parent, &decisions).map_err(refused)?;
            let folder =
                notebook_kernel::TrustedFolder::check(&folder, &decisions).map_err(refused)?;
            let resolved = vec![folder.path().to_owned(), parent.path().to_owned()];
            let Python {
                environment, host, ..
            } = python;
            let interpreter = notebook_kernel::interpreter(folder.path(), environment.as_deref());
            let dir = notebook_kernel::script_dir()
                .ok_or_else(|| tr!("workbench-lens-notebook-no-state-dir").to_string())?;
            let script = notebook_kernel::write_script(&dir).map_err(|error| error.to_string())?;
            let spec = KernelSpec {
                python: interpreter,
                cwd: folder,
                file,
                script,
                env: Vec::new(),
            };
            let kernel = Kernel::start(spec, &*host).map_err(|error| error.to_string())?;
            Ok((kernel, resolved))
        });
        let path = path.to_owned();
        engine.starting = Some(cx.spawn(async move |hub, cx| {
            let started = started.await;
            hub.update(cx, |hub, cx| hub.started(&path, generation, started, cx))
                .ok();
        }));
    }

    /// `path`'s kernel `generation` started, or couldn't.
    fn started(
        &mut self,
        path: &Path,
        generation: u64,
        started: Result<(Kernel, Vec<PathBuf>), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(engine) = self.engines.get_mut(path) else {
            return;
        };
        if engine.generation != generation {
            return;
        }
        engine.starting = None;
        let kernel = match started {
            Ok((kernel, resolved)) => {
                engine.folders.extend(resolved);
                kernel
            }
            Err(error) => {
                let name = file_name(Some(path));
                let message = tr!(
                    "workbench-lens-notebook-start-failed",
                    file = name,
                    error = error
                );
                toast::show(cx, Toast::error(message));
                fail_queued(engine, &mut self.docs, |_| true);
                engine.status = None;
                engine.folders.clear();
                return self.refresh_path(path, cx);
            }
        };
        let events = kernel.events();
        engine.kernel = Some(kernel);
        // The runs that waited through a death are this kernel's now: should
        // it die too, they fail with it.
        for queued in &mut engine.queue {
            queued.after_death = false;
        }
        let key = path.to_owned();
        engine.events = Some(cx.spawn(async move |hub, cx| {
            while let Ok(event) = events.recv().await {
                let heard = hub.update(cx, |hub, cx| hub.heard(&key, generation, event, cx));
                if heard.is_err() {
                    break;
                }
            }
        }));
        self.dispatch(path, cx);
    }

    /// What `path`'s kernel `generation` said.
    fn heard(&mut self, path: &Path, generation: u64, event: KernelEvent, cx: &mut Context<Self>) {
        let Some(engine) = self.engines.get_mut(path) else {
            return;
        };
        if engine.generation != generation {
            return;
        }
        let docs = &mut self.docs;
        let mut dispatch = false;
        let mut decode = None;
        match event {
            KernelEvent::Ready { .. } => {}
            KernelEvent::Started { cell } => {
                if let Some(state) = taking(engine, docs, cell) {
                    state.run = Some(RunState::Running(Instant::now()));
                }
            }
            KernelEvent::Stream {
                cell: Some(cell),
                name,
                text,
            } => {
                let kind = match name {
                    StreamName::Stdout => Kind::Stdout,
                    StreamName::Stderr => Kind::Stderr,
                };
                if let Some(state) = taking(engine, docs, cell) {
                    state.output.stream(kind, &text);
                }
            }
            KernelEvent::Stream { cell: None, .. } => {}
            KernelEvent::ExecuteResult { cell, text } => {
                if let Some(state) = taking(engine, docs, cell) {
                    state.output.result(&text);
                }
            }
            KernelEvent::Image { cell, mime, data } => {
                if mime == "image/png"
                    && let Some(state) = taking(engine, docs, cell)
                    && let Admitted::Decode(id) = state.output.image(data)
                {
                    let image = state.output.images.last().expect("just kept");
                    decode = Some((id, image.bytes.clone()));
                }
            }
            KernelEvent::Error {
                cell,
                ename,
                evalue,
                traceback,
            } => {
                if let Some(state) = taking(engine, docs, cell) {
                    state.output.error(&ename, &evalue, &traceback, Some(path));
                }
            }
            KernelEvent::Done { cell, ok } => {
                let batch = (engine.running)
                    .filter(|(running, _)| *running == cell)
                    .map(|(_, batch)| batch);
                if batch.is_some() {
                    engine.running = None;
                }
                if let Some(state) = taking(engine, docs, cell) {
                    let started = match state.run {
                        Some(RunState::Running(started)) => Some(started),
                        _ => None,
                    };
                    state.current = None;
                    state.output.open = None;
                    state.run = Some(match (ok, started) {
                        (true, Some(started)) => RunState::Done(started.elapsed()),
                        (true, None) => RunState::Done(Duration::ZERO),
                        (false, _) => RunState::Failed,
                    });
                }
                // A cell that fails stops the rest of its batch: the kernel
                // has only ever the one cell, so none of them has started.
                // Its batch is the running run's, whether or not its cell
                // still takes its events.
                engine.runs.remove(&cell);
                if let Some(batch) = batch
                    && !ok
                {
                    cancel_batch(engine, docs, batch);
                }
                dispatch = true;
            }
            KernelEvent::Failed { cell, why } => {
                if engine.running.is_some_and(|(running, _)| running == cell) {
                    engine.running = None;
                }
                if let Some(owner) = engine.runs.remove(&cell)
                    && let Some(state) = cell_of(docs, owner)
                    && state
                        .current
                        .as_ref()
                        .is_some_and(|current| current.run == cell)
                {
                    state.current = None;
                    state.run = match why {
                        // Never ran: as it was.
                        Failure::Cancelled => state.before,
                        Failure::QueueFull | Failure::Died | Failure::ShutDown => {
                            Some(RunState::Failed)
                        }
                    };
                }
                dispatch = true;
            }
            KernelEvent::Died { status, .. } => {
                engine.status = Some(Status::Dead);
                // Its cell and those given it fail; the runs asked for once it
                // was dying wait for the next.
                if let Some((run, _)) = engine.running.take()
                    && let Some(owner) = engine.runs.remove(&run)
                    && let Some(state) = cell_of(docs, owner)
                    && state
                        .current
                        .as_ref()
                        .is_some_and(|current| current.run == run)
                {
                    state.current = None;
                    state.run = Some(RunState::Failed);
                }
                fail_queued(engine, docs, |queued| !queued.after_death);
                engine.kernel = None;
                engine.folders.clear();
                if let Some(next) = engine.next.take() {
                    let (hub, path) = (cx.entity(), path.to_owned());
                    cx.defer(move |cx| {
                        hub.update(cx, |hub, cx| {
                            hub.start(&path, next.folder, next.parent, next.python, cx)
                        })
                    });
                }
                if !engine.told {
                    engine.told = true;
                    let name = file_name(Some(path));
                    let status = match status {
                        Some(status) => {
                            match (status.code(), crate::agent_command::signal_of(&status)) {
                                (Some(code), _) => {
                                    tr!(
                                        "workbench-lens-notebook-exit-code",
                                        code = code.to_string()
                                    )
                                }
                                (None, Some(signal)) => tr!(
                                    "workbench-lens-notebook-exit-signal",
                                    signal = signal.to_string()
                                ),
                                (None, None) => tr!("workbench-lens-notebook-exit-unknown"),
                            }
                        }
                        None => tr!("workbench-lens-notebook-exit-unknown"),
                    };
                    let message = tr!(
                        "workbench-lens-notebook-died",
                        file = name,
                        status = status.to_string()
                    );
                    toast::show(cx, Toast::error(message));
                }
            }
        }
        if let Some((id, bytes)) = decode {
            self.decode(id, bytes, cx);
        }
        if dispatch {
            self.dispatch(path, cx);
        }
        if let Some(engine) = self.engines.get_mut(path)
            && engine.status != Some(Status::Dead)
            && engine.kernel.is_some()
        {
            engine.status = Some(match engine.running.is_none() && engine.queue.is_empty() {
                true => Status::Idle,
                false => Status::Busy,
            });
        }
        self.refresh_path(path, cx);
    }

    /// Decodes image `id`'s `bytes` on the background executor, its task kept
    /// by the image: dropped with it, which cancels the decode.
    fn decode(&mut self, id: u64, bytes: Arc<Vec<u8>>, cx: &mut Context<Self>) {
        let svg = cx.svg_renderer();
        let task = cx.spawn(async move |hub, cx| {
            let image = cx
                .background_spawn(async move { images::decode(&bytes, svg) })
                .await;
            hub.update(cx, |hub, cx| hub.decoded(id, image, cx)).ok();
        });
        let image = (self.docs.values_mut())
            .flat_map(|doc| doc.cells.iter_mut())
            .flat_map(|cell| cell.output.images.iter_mut())
            .find(|image| image.id == id);
        if let Some(image) = image {
            image.task = Some(task);
        }
    }

    /// The caret to the first row of the cell after `at`, or, at the last
    /// cell, to a new cell added after it.
    fn advance(
        &mut self,
        key: DocKey,
        at: usize,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.docs.get(&key) else {
            return;
        };
        match doc.cells.get(at + 1) {
            Some(next) => {
                let row = next.rows.start;
                editor.update(cx, |editor, cx| {
                    let offset = editor.model().text().row_start(row);
                    editor.select_and_reveal(offset..offset, cx);
                });
            }
            None => {
                editor.update(cx, |editor, cx| {
                    let text = editor.model().text();
                    let len = text.len();
                    // A last row that is empty: the text ends a row, or is
                    // empty. Measured by rows, not by slicing a byte.
                    let ends_a_row = text.row_len(text.row_count() - 1) == 0;
                    let cell = match ends_a_row {
                        true => verbatim!("\n# %%\n"),
                        false => verbatim!("\n\n# %%\n"),
                    };
                    editor.edit_and_reveal(|_| vec![(len..len, cell.to_owned())], cx);
                    let end = editor.model().text().len();
                    editor.select_and_reveal(end..end, cx);
                });
                self.look(editor.entity_id(), cx);
            }
        }
    }
}

/// The editor's version, whether it's Python, and its path.
fn facts(editor: &Entity<EditorView>, cx: &App) -> (Version, bool, Option<PathBuf>) {
    let view = editor.read(cx);
    let python =
        (view.syntax()).is_some_and(|syntax| syntax.language().name() == verbatim!("python"));
    let model = view.model();
    (
        model.snapshot().version(),
        python,
        model.path().map(Path::to_owned),
    )
}

/// `editor`'s blocks, ours replaced by `blocks`, the other hosts' kept.
fn set_ours(editor: &mut EditorView, blocks: Vec<HostBlock>, cx: &mut Context<EditorView>) {
    let mut all: Vec<HostBlock> = (editor.blocks().iter())
        .filter(|block| !is_ours(block.id))
        .cloned()
        .collect();
    all.extend(blocks);
    editor.set_blocks(all, cx);
}

pub(crate) fn is_ours(id: u64) -> bool {
    id >> 48 == IDS >> 48
}

fn file_name(path: Option<&Path>) -> String {
    crate::pane::file_name(path)
}

/// The cell a run is `owner`'s.
fn cell_of(docs: &mut HashMap<DocKey, Doc>, owner: Owner) -> Option<&mut CellState> {
    let doc = docs.get_mut(&owner.doc)?;
    doc.cells.iter_mut().find(|state| state.key == owner.cell)
}

/// The cell taking run `run`'s events: at the first, its output is cleared
/// and becomes the run's, of the code the run runs.
fn taking<'a>(
    engine: &Engine,
    docs: &'a mut HashMap<DocKey, Doc>,
    run: CellId,
) -> Option<&'a mut CellState> {
    let owner = *engine.runs.get(&run)?;
    let state = cell_of(docs, owner)?;
    let current = state
        .current
        .as_mut()
        .filter(|current| current.run == run)?;
    if !std::mem::replace(&mut current.first, true) {
        state.ran = Some(current.code.clone());
        state.stale = false;
        state.output = Output::default();
        state.show_all = false;
    }
    Some(state)
}

/// The runs of `batch` still waiting are cancelled: their cells as they
/// were.
fn cancel_batch(engine: &mut Engine, docs: &mut HashMap<DocKey, Doc>, batch: u64) {
    let (cancelled, kept) = std::mem::take(&mut engine.queue)
        .into_iter()
        .partition(|queued| queued.batch == batch);
    engine.queue = kept;
    for queued in cancelled {
        let Some(owner) = engine.runs.remove(&queued.run) else {
            continue;
        };
        if let Some(state) = cell_of(docs, owner) {
            state.current = None;
            state.run = state.before;
        }
    }
}

/// Fails the runs waiting that are `failing`, none having started: their
/// outputs, and what those were made by, kept.
fn fail_queued(
    engine: &mut Engine,
    docs: &mut HashMap<DocKey, Doc>,
    failing: impl Fn(&Queued) -> bool,
) {
    let (failed, kept) = std::mem::take(&mut engine.queue)
        .into_iter()
        .partition(|queued| failing(queued));
    engine.queue = kept;
    for queued in failed {
        let Some(owner) = engine.runs.remove(&queued.run) else {
            continue;
        };
        if let Some(state) = cell_of(docs, owner) {
            state.current = None;
            state.run = Some(RunState::Failed);
        }
    }
}

impl Engine {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            kernel: None,
            generation: 0,
            status: None,
            queue: VecDeque::new(),
            running: None,
            runs: HashMap::new(),
            starting: None,
            events: None,
            told: false,
            next: None,
            folders: Vec::new(),
            trust: TrustKeys::local(),
        }
    }

    /// Whether the kernel, if one was started, may still run: where it runs
    /// and the file's folder both trusted, on its window's machine.
    fn still_trusted(&self, cx: &App) -> bool {
        let trusted = |folder: &Path| self.trust.decided(folder, cx) == Some(true);
        self.folders.iter().all(|folder| trusted(folder))
    }

    /// Hands the kernel the next run waiting, if it's alive and has none.
    fn dispatch(&mut self) {
        let Some(kernel) = self.kernel.as_ref().filter(|kernel| kernel.is_alive()) else {
            return;
        };
        if self.running.is_some() {
            return;
        }
        let Some(next) = self.queue.pop_front() else {
            return;
        };
        kernel.execute(next.run, &next.code, &self.path, next.line);
        self.running = Some((next.run, next.batch));
    }
}

impl Doc {
    fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            headers: Rc::default(),
            cells: Vec::new(),
        }
    }

    /// Takes `cells`, `text`'s parse, keeping each cell's state whose
    /// marker is still at a marker row's start. The runs of the cells
    /// dropped.
    fn update_cells(
        &mut self,
        cells: &[notebook_cells::Cell],
        snapshot: &BufferSnapshot,
        text: &str,
        next_key: &mut u64,
    ) -> Vec<CellId> {
        let rows = snapshot.text();
        let mut old = std::mem::take(&mut self.cells);
        for cell in cells {
            let found = match cell.marker_row {
                None => old.iter().position(|state| state.marker.is_none()),
                // After a deletion, anchors before it can come to rest on a
                // later marker's start: that one is the marker's own.
                Some(row) => {
                    let start = rows.row_start(row);
                    old.iter().rposition(|state| {
                        (state.marker.as_ref()).and_then(|marker| resolve(snapshot, marker))
                            == Some(start)
                    })
                }
            };
            let mut state = match found {
                Some(ix) => old.remove(ix),
                None => {
                    let key = *next_key;
                    *next_key += 1;
                    let marker =
                        (cell.marker_row).map(|row| snapshot.anchor_after(rows.row_start(row)));
                    CellState::new(key, marker, cell.kind)
                }
            };
            let source = notebook_cells::cell_source(cell, text);
            state.kind = cell.kind;
            state.marker_row = cell.marker_row;
            state.rows = cell.rows.clone();
            state.code = source.code;
            state.first_line = source.first_line;
            self.cells.push(state);
        }
        (old.into_iter())
            .filter_map(|state| state.current.map(|current| current.run))
            .collect()
    }

    /// The headers of the code cells with markers.
    fn headers(&self, trusted: bool) -> Vec<Header> {
        let item = |title: SharedString, command: Option<&'static str>, warning: bool| HeaderItem {
            title,
            command,
            warning,
        };
        (self.cells.iter())
            .filter(|cell| cell.kind == CellKind::Code)
            .filter_map(|cell| {
                let marker = cell.marker?;
                let run = tr!("workbench-lens-notebook-run-cell");
                let below = tr!("workbench-lens-notebook-run-below");
                let items = match (self.path.is_some(), trusted) {
                    (false, _) => vec![
                        item(run, None, false),
                        item(below, None, false),
                        item(tr!("workbench-lens-notebook-save"), None, true),
                    ],
                    (true, false) => vec![item(
                        tr!("workbench-lens-notebook-trust"),
                        Some(TRUST),
                        false,
                    )],
                    (true, true) => {
                        let mut items = vec![
                            item(run, Some(RUN_CELL), false),
                            item(below, Some(RUN_BELOW), false),
                        ];
                        if let Some(state) = cell.run {
                            let (title, warning) = match state {
                                RunState::Queued => (tr!("workbench-lens-notebook-queued"), false),
                                RunState::Running(_) => {
                                    (tr!("workbench-lens-notebook-running"), false)
                                }
                                RunState::Done(took) => (duration(took), false),
                                RunState::Failed => (tr!("workbench-lens-notebook-failed"), true),
                            };
                            items.push(item(title, None, warning));
                        }
                        if cell.is_stale() {
                            items.push(item(tr!("workbench-lens-notebook-stale"), None, true));
                        }
                        if !cell.show_all && cell.output.lines.len() > MAX_OUTPUT_ROWS {
                            items.push(item(
                                tr!("workbench-lens-notebook-show-all"),
                                Some(SHOW_ALL),
                                false,
                            ));
                        }
                        items
                    }
                };
                Some(Header { marker, items })
            })
            .collect()
    }

    /// The output blocks of every cell, each after its cell's last row:
    /// above the next cell's marker row, or after the last row.
    fn blocks(&self, snapshot: &BufferSnapshot, calibration: Calibration) -> Vec<HostBlock> {
        let text = snapshot.text();
        let mut blocks = Vec::new();
        for (ix, cell) in self.cells.iter().enumerate() {
            if cell.output.lines.is_empty() && cell.output.images.is_empty() {
                continue;
            }
            let next = (self.cells.get(ix + 1))
                .and_then(|next| next.marker.as_ref())
                .and_then(|marker| resolve(snapshot, marker));
            let above = next.map_or(text.row_count(), |offset| text.offset_to_point(offset).row);
            for (segment, piece) in cell.layout().into_iter().enumerate() {
                let id = block_id(cell.key, segment);
                let (rows, kind) = match piece {
                    Piece::Text { tint, lines, more } => {
                        let lines = cell.shown(lines, more);
                        let words = lines.iter().map(|line| line.words.clone()).collect();
                        let rows = lines.len() as u32;
                        let lines = lines.into_iter().map(|line| line.text).collect();
                        (rows, HostBlockKind::Lines { lines, tint, words })
                    }
                    Piece::Image(ix) => {
                        let image = &cell.output.images[ix];
                        match image.look {
                            Look::Failed(why) => {
                                let text = match why {
                                    Why::Broken => tr!("workbench-lens-notebook-image-failed"),
                                    Why::Restarted => {
                                        tr!("workbench-lens-notebook-image-restarted")
                                    }
                                };
                                let kind = HostBlockKind::Lines {
                                    lines: vec![text],
                                    tint: Tint::Warning,
                                    words: Vec::new(),
                                };
                                (1, kind)
                            }
                            _ => (
                                images::rows(image.size, calibration),
                                HostBlockKind::Reserve,
                            ),
                        }
                    }
                };
                blocks.push(HostBlock {
                    above,
                    rows,
                    kind,
                    id,
                });
            }
        }
        blocks
    }
}

/// `took`, as a header says it: `3 ms`, `1.2 s`.
fn duration(took: Duration) -> SharedString {
    let ms = took.as_millis();
    match ms < 1000 {
        true => tr!("workbench-lens-notebook-ms", ms = ms.to_string()),
        false => tr!(
            "workbench-lens-notebook-seconds",
            seconds = format!("{:.1}", took.as_secs_f64())
        ),
    }
}

/// An output line as a block shows it.
struct Shown {
    text: SharedString,
    words: Vec<Range<usize>>,
}

impl CellState {
    fn new(key: u64, marker: Option<Anchor>, kind: CellKind) -> Self {
        Self {
            key,
            marker,
            kind,
            marker_row: None,
            rows: 0..0,
            code: String::new(),
            first_line: 1,
            ran: None,
            stale: false,
            run: None,
            before: None,
            current: None,
            output: Output::default(),
            show_all: false,
        }
    }

    fn is_stale(&self) -> bool {
        self.ran
            .as_ref()
            .is_some_and(|ran| self.stale || *ran != self.code)
    }

    fn clear(&mut self) {
        self.output = Output::default();
        self.show_all = false;
        self.ran = None;
        self.stale = false;
        self.before = None;
        if self.current.is_none() {
            self.run = None;
        }
    }

    /// The output's pieces, in the order they came: runs of lines of one
    /// tint (all of the lines, or at most [`MAX_OUTPUT_ROWS`] rows of them,
    /// the last of which then says how many more there are) and the images
    /// between them. An image past the lines shown comes after them.
    fn layout(&self) -> Vec<Piece> {
        let lines = &self.output.lines;
        let shown = match self.show_all || lines.len() <= MAX_OUTPUT_ROWS {
            true => lines.len(),
            false => MAX_OUTPUT_ROWS - 1,
        };
        let mut pieces: Vec<Piece> = Vec::new();
        let text = |pieces: &mut Vec<Piece>, from: usize, to: usize| {
            let mut start = from;
            for ix in from..to {
                let tint = lines[ix].kind.tint();
                if ix > start && lines[ix - 1].kind.tint() != tint {
                    pieces.push(Piece::Text {
                        tint: lines[start].kind.tint(),
                        lines: start..ix,
                        more: 0,
                    });
                    start = ix;
                }
            }
            if to > start {
                pieces.push(Piece::Text {
                    tint: lines[start].kind.tint(),
                    lines: start..to,
                    more: 0,
                });
            }
        };
        let mut cursor = 0;
        for ix in 0..self.output.images.len() {
            let to = self.output.images[ix].at.min(shown).max(cursor);
            text(&mut pieces, cursor, to);
            cursor = to;
            pieces.push(Piece::Image(ix));
        }
        text(&mut pieces, cursor, shown);
        let more = lines.len() - shown;
        if more > 0 {
            let last = pieces.iter_mut().rev().find_map(|piece| match piece {
                Piece::Text { more, .. } => Some(more),
                Piece::Image(_) => None,
            });
            if let Some(last) = last {
                *last = more;
            }
        }
        pieces
    }

    /// The lines `range` of the output as a block shows them, then, if
    /// `more` isn't zero, the row saying how many more there are.
    fn shown(&self, range: Range<usize>, more: usize) -> Vec<Shown> {
        let mut shown: Vec<Shown> = self.output.lines[range]
            .iter()
            .map(|line| Shown {
                text: line.text.clone().into(),
                words: line.target.iter().map(|(_, words)| words.clone()).collect(),
            })
            .collect();
        if more > 0 {
            shown.push(Shown {
                text: tr!("workbench-lens-notebook-more", count = more),
                words: Vec::new(),
            });
        }
        shown
    }

    /// The text of [`Self::layout`], in runs of one tint.
    #[cfg(all(test, unix))]
    fn segments(&self) -> Vec<(Tint, Vec<Shown>)> {
        (self.layout().into_iter())
            .filter_map(|piece| match piece {
                Piece::Text { tint, lines, more } => Some((tint, self.shown(lines, more))),
                Piece::Image(_) => None,
            })
            .collect()
    }
}

/// A run of a cell's output: one block.
enum Piece {
    /// Output lines `lines` of one tint, and the row saying how many are
    /// cut, after them, if `more` isn't zero.
    Text {
        tint: Tint,
        lines: Range<usize>,
        more: usize,
    },
    /// The cell's image of that index.
    Image(usize),
}

/// The id of block `segment` of the output of the cell keyed `key`.
fn block_id(key: u64, segment: usize) -> u64 {
    let mask = (1 << SEGMENT_BITS) - 1;
    IDS | ((key << SEGMENT_BITS) & ((1 << 48) - 1)) | (segment as u64 & mask)
}

impl Output {
    /// Ends the line taking stream text.
    fn close(&mut self) {
        self.open = None;
    }

    /// `text`, written to a stream of `kind`: lines merged across chunks, a
    /// `\r` starting its line again, ANSI escapes dropped.
    fn stream(&mut self, kind: Kind, text: &str) {
        let mut text = std::mem::take(&mut self.escape) + text;
        let cut = strip_ansi(&text);
        self.escape = text.split_off(cut.1);
        for ch in cut.0.chars() {
            match ch {
                '\n' => {
                    self.line(kind);
                    self.open = None;
                }
                '\r' => {
                    self.line(kind);
                    if let Some((_, cr)) = &mut self.open {
                        *cr = true;
                    }
                }
                ch => {
                    self.line(kind);
                    let cr = (self.open.as_mut()).is_some_and(|(_, cr)| std::mem::take(cr));
                    let line = self.lines.last_mut().expect("just opened");
                    if cr {
                        line.text.clear();
                    }
                    line.text.push(ch);
                }
            }
        }
    }

    /// The line taking `kind`'s text, opened if none is.
    fn line(&mut self, kind: Kind) {
        if self.open.is_none_or(|(open, _)| open != kind) {
            self.lines.push(OutLine {
                text: String::new(),
                kind,
                target: None,
            });
            self.open = Some((kind, false));
        }
    }

    /// An image the kernel sent, as PNG `bytes`: kept after the lines so far
    /// unless the run has sent too many or it's too big, which says so in a
    /// row. [`Admitted::Decode`] if it's to be decoded.
    fn image(&mut self, bytes: Vec<u8>) -> Admitted {
        self.close();
        self.images_sent += 1;
        if self.images_sent > images::MAX_PER_RUN {
            // Said once.
            if self.images_sent == images::MAX_PER_RUN + 1 {
                let note = tr!("workbench-lens-notebook-image-too-many");
                self.push(note.to_string(), Kind::Stderr, None);
            }
            return Admitted::Shown;
        }
        if bytes.len() > images::MAX_BYTES {
            let note = tr!("workbench-lens-notebook-image-too-big");
            self.push(note.to_string(), Kind::Stderr, None);
            return Admitted::Shown;
        }
        let image = OutImage::new(bytes, self.lines.len());
        let admitted = match image.look {
            Look::Decoding => Admitted::Decode(image.id),
            _ => Admitted::Shown,
        };
        self.images.push(image);
        admitted
    }

    /// The kernel restarted: the decoded pictures are let go.
    fn restarted(&mut self) {
        self.images.iter_mut().for_each(OutImage::restarted);
    }

    /// A cell's last expression's `repr`.
    fn result(&mut self, repr: &str) {
        self.close();
        for (ix, line) in repr.split('\n').enumerate() {
            let text = match ix {
                0 => tr!("workbench-lens-notebook-out", repr = line).to_string(),
                _ => line.to_owned(),
            };
            self.push(text, Kind::Result, None);
        }
    }

    /// The exception that ended a cell: `ename: evalue`, then its
    /// traceback, each row naming a line of `path` a target.
    fn error(&mut self, ename: &str, evalue: &str, traceback: &[String], path: Option<&Path>) {
        self.close();
        let heading = match evalue.is_empty() {
            true => ename.to_owned(),
            false => [ename, verbatim!(": "), evalue].concat(),
        };
        let heading: Vec<&str> = heading.split('\n').collect();
        let mut rows: Vec<&str> = traceback
            .iter()
            .flat_map(|entry| entry.split('\n'))
            .collect();
        // Python's traceback ends with the heading: shown once, first.
        if rows.ends_with(&heading) {
            rows.truncate(rows.len() - heading.len());
        }
        for line in heading {
            self.push(line.to_owned(), Kind::Error, None);
        }
        for row in rows {
            let target = path.and_then(|path| target(row, path));
            self.push(row.to_owned(), Kind::Error, target);
        }
    }

    fn push(&mut self, text: String, kind: Kind, target: Option<(u32, Range<usize>)>) {
        self.lines.push(OutLine { text, kind, target });
    }
}

/// The row of `path` that traceback row `row` names (`File "<path>",
/// line N`), and the bytes saying so.
fn target(row: &str, path: &Path) -> Option<(u32, Range<usize>)> {
    let start = row.find(verbatim!("File \""))?;
    let name_start = start + verbatim!("File \"").len();
    let name_len = row[name_start..].find('"')?;
    let name = &row[name_start..name_start + name_len];
    let rest = &row[name_start + name_len..];
    let digits_from = rest.strip_prefix(verbatim!("\", line "))?;
    let digits = digits_from.bytes().take_while(u8::is_ascii_digit).count();
    let line: u32 = digits_from[..digits].parse().ok()?;
    if Path::new(name) != path || line == 0 {
        return None;
    }
    let end = name_start + name_len + verbatim!("\", line ").len() + digits;
    Some((line - 1, start..end))
}

/// `text` without its ANSI escapes, and where an escape it ends inside of
/// starts (its length, if none).
fn strip_ansi(text: &str) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut ix = 0;
    let mut kept = 0;
    while ix < bytes.len() {
        if bytes[ix] != 0x1b {
            ix += 1;
            continue;
        }
        out.push_str(&text[kept..ix]);
        let start = ix;
        let end = match bytes.get(ix + 1) {
            None => return (out, start),
            // CSI: parameters and intermediates, then a final byte.
            Some(b'[') => (bytes[ix + 2..].iter())
                .position(|byte| (0x40..=0x7e).contains(byte))
                .map(|at| ix + 2 + at + 1),
            // OSC: up to BEL or ST.
            Some(b']') => {
                let body = &bytes[ix + 2..];
                let bel = body.iter().position(|&byte| byte == 0x07).map(|at| at + 1);
                let st = body
                    .windows(2)
                    .position(|pair| pair == b"\x1b\\")
                    .map(|at| at + 2);
                match (bel, st) {
                    (Some(bel), Some(st)) => Some(ix + 2 + bel.min(st)),
                    (Some(end), None) | (None, Some(end)) => Some(ix + 2 + end),
                    (None, None) => None,
                }
            }
            // Any other: the escape and one character.
            Some(_) => {
                let next = text[ix + 1..].chars().next().map_or(1, char::len_utf8);
                Some(ix + 1 + next)
            }
        };
        let Some(end) = end else {
            return (out, start);
        };
        ix = end;
        kept = end;
    }
    out.push_str(&text[kept..]);
    (out, text.len())
}

/// For tests: the kernel of the file `editor` shows, if it has one.
#[cfg(all(test, unix))]
fn kernel_of<'a>(editor: &Entity<EditorView>, cx: &'a App) -> Option<&'a Kernel> {
    let hub = cx.try_global::<HubGlobal>()?.0.read(cx);
    let key = hub.editors.get(&editor.entity_id())?.gated?;
    let path = hub.docs.get(&key)?.path.as_ref()?;
    hub.engines.get(path)?.kernel.as_ref()
}

/// For tests: the pid of the kernel of the file `editor` shows, if it has
/// one running.
#[cfg(all(test, unix))]
pub(crate) fn kernel_pid(editor: &Entity<EditorView>, cx: &App) -> Option<u32> {
    let kernel = kernel_of(editor, cx)?;
    kernel.is_alive().then(|| kernel.pid())
}

/// For tests: whether the kernel of the file `editor` shows is alive, if
/// it has one.
#[cfg(all(test, unix))]
pub(crate) fn kernel_alive(editor: &Entity<EditorView>, cx: &App) -> Option<bool> {
    kernel_of(editor, cx).map(Kernel::is_alive)
}

/// For tests: whether any file has a kernel or one starting.
#[cfg(all(test, unix))]
pub(crate) fn any_kernel(cx: &App) -> bool {
    cx.try_global::<HubGlobal>().is_some_and(|hub| {
        (hub.0.read(cx).engines.values())
            .any(|engine| engine.kernel.is_some() || engine.starting.is_some())
    })
}

#[cfg(all(test, unix))]
pub(crate) use tests_support::*;

#[cfg(all(test, unix))]
mod tests_support {
    use super::*;

    /// For tests: `text`, written to a stream, as an output's lines.
    pub(crate) fn streamed(chunks: &[&str]) -> Vec<String> {
        let mut output = Output::default();
        for chunk in chunks {
            output.stream(Kind::Stdout, chunk);
        }
        output.lines.into_iter().map(|line| line.text).collect()
    }

    /// For tests: the blocks of a cell's output of `lines` stdout lines,
    /// then `alternations` stderr and stdout lines in turn, then an error,
    /// all shown if `show_all`: each one's id, tint and rows.
    pub(crate) fn output_blocks(
        lines: usize,
        alternations: usize,
        show_all: bool,
    ) -> Vec<(u64, Tint, Vec<String>)> {
        let mut cell = CellState::new(5, None, CellKind::Code);
        for n in 0..lines {
            cell.output.stream(Kind::Stdout, &format!("{n}\n"));
        }
        for n in 0..alternations {
            let kind = [Kind::Stderr, Kind::Stdout][n % 2];
            cell.output.stream(kind, &format!("{n}\n"));
        }
        cell.output.error("ValueError", "x", &[], None);
        cell.show_all = show_all;
        (cell.segments().into_iter().enumerate())
            .map(|(ix, (tint, lines))| {
                let lines = lines
                    .into_iter()
                    .map(|line| line.text.to_string())
                    .collect();
                (block_id(cell.key, ix), tint, lines)
            })
            .collect()
    }

    /// For tests: an output given `sends` as images in turn, the lines
    /// between them none: how many images it keeps, and its lines.
    pub(crate) fn image_output(sends: Vec<Vec<u8>>) -> (usize, Vec<String>) {
        let mut output = Output::default();
        for bytes in sends {
            output.image(bytes);
        }
        let lines = output.lines.iter().map(|line| line.text.clone()).collect();
        (output.images.len(), lines)
    }

    /// For tests: the row and bytes a traceback row names in `path`.
    pub(crate) fn traceback_target(row: &str, path: &Path) -> Option<(u32, Range<usize>)> {
        target(row, path)
    }
}
