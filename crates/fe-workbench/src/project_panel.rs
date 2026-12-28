//! The project panel, the right dock's Explorer's Folders view: the lazy
//! file tree, listed off the main thread and kept current by a file
//! watcher.
//!
//! One row is selected, kept by node so it survives rows above it changing.
//! Clicks and the keys of [`init`]'s registry (in the panel's
//! [`KEY_CONTEXT`]) move it; [`ProjectPanel::reveal`] selects a file's row,
//! expanding its collapsed ancestors.
//!
//! Several rows can be selected, as VS Code's explorer and JetBrains'
//! project view select them: shift-click selects the rows the list shows
//! from the anchor (the row last clicked alone or cmd-clicked) to the one
//! clicked, cmd-click (ctrl-click off macOS) selects one more or one fewer,
//! and shift-up and shift-down extend from the anchor a row at a time,
//! each saying how many are selected to a screen reader. A plain click, or
//! any other move, selects one again, and so does a filter. One of them is
//! the primary, the row last clicked or moved to: the keys move from it,
//! and what names one entry (rename, new file or folder, reveal) acts on it
//! alone. Delete, cut, copy, duplicate and copy path act on every selected
//! row the list shows ([`ProjectPanel::selection`]).
//!
//! The tree's first row is the root, the folder's name in its own case;
//! rows are 24 px, in UI body. While the window's folder isn't trusted the
//! root's row ends with Restricted Mode's shield, which reviews its trust
//! ([`ProjectPanel::set_restricted`]). The dock's header names the view
//! ("Project") and carries its actions ([`pane_actions`]).
//!
//! Rows show git's status as the Changes panel lists it
//! ([`ProjectPanel::set_git_statuses`]), in the theme's `vcs.*` colours
//! ([`vcs_color`]): a changed file's name in its status's colour with its
//! letter at the row's end, and a folder holding changes, expanded or
//! collapsed, in the colour of the highest-precedence status beneath it
//! with a 6 px dot centred where a letter goes. While the root is in a git
//! repository every row keeps that column, empty until a status lands
//! ([`TreeRow::reserve_badge`]), so no name moves or ellipsizes anew when
//! statuses arrive; outside one no row has it. That's asked again as a
//! watcher batch touches the root's `.git`, as statuses land, and every
//! [`REPOSITORY_POLL`] while none show, the watcher not covering the
//! folders above the root: so a repository made or removed while the tree
//! shows is followed, one above it before its statuses come.
//!
//! The file operations on the selected row (new file and folder, rename,
//! move to the Trash, duplicate, copy path) are in [`ops`]; expanding and
//! collapsing every folder, toggling ignored entries and refreshing are in
//! [`nav`]; cutting, copying and pasting entries are in [`clipboard`];
//! filtering the rows by name is in [`filter`]; the right-click menu that
//! offers them is in [`menu`], with Select for Compare, Compare with Selected
//! and Compare Selected, which have the workbench compare two files or two
//! folders ([`PanelEvent::Compare`]); the header's New menu, with typed files and
//! their [`templates`], is in [`new_menu`]; dragging rows onto a folder to
//! move or copy them is in [`drag`].

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    io,
    ops::Range,
    path::{Component, Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use fe_command::{Actor, CommandTarget, ContextPredicate, Dispatched, Effect, Registry};
use fe_git::ChangeKind;
use fe_gpui::commands::RunCommand;
use fe_host::{FileKind, HostSet};
use fe_project::{
    EntryKind, FileTree, FsChange, Listed, MarkerCache, MarkerProbe, Markers, NodeId, TreeOptions,
};
use fe_ui::{
    ActiveTheme as _, BuildFiles, FolderContext, Icon, IconRef, ROW_HEIGHT, Role, TreeRow, UI_BODY,
    file_icon_ref, folder_icon_ref_in, folder_icon_ref_named,
};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Global, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Render, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px,
    uniform_list,
};
use kiln_l10n::{Text, text, tr, verbatim};
use kiln_shell::PaneAction;

use crate::git_panel;
use crate::trust::{MANAGE_TRUST, Restricted};
use crate::workbench::toast::{self, Toast};
use ops::EditKind;

/// The sidebar's Explorer, whose views are the project tree ([`FOLDERS`])
/// over the outline ([`crate::outline_panel::VIEW`]). Its id is the
/// project panel's of before, which layouts saved then name.
pub(crate) const SIDEBAR: crate::dock::SidebarPanel = crate::dock::SidebarPanel {
    panel: crate::DockPanel::new("project"),
    name: "Project",
    icon: fe_ui::Icon::Files,
    show_command: "dock.show_project",
    show_op: crate::dock::DockOp::ShowProject,
    order: 10,
    always_on_rail: true,
    focus_on_show: false,
};

/// The project tree's view in the Explorer.
pub(crate) const FOLDERS: kiln_shell::ViewId = kiln_shell::ViewId("folders");

/// The key context the panel's element sets.
pub(crate) const KEY_CONTEXT: &str = "project_panel";

/// [`KEY_CONTEXT`] with vim on, for its netrw and nvim-tree keys, unless
/// the name field or the filter's box is open.
const VIM_KEY_CONTEXT: &str = verbatim!("project_panel vim");

/// The workbench's command that selects the active editor's file.
const REVEAL_ACTIVE: &str = verbatim!("project_panel.reveal_active");

/// The root row's text's inset: where a depth-0 row's chevron starts, its
/// selection box's inset and the row's padding.
const ROOT_INSET: gpui::Pixels = px(10.);

/// The root row's Restricted Mode shield, a button: its element id and
/// debug selector.
pub(crate) const RESTRICTED_ID: &str = verbatim!("project-root-restricted");

/// The shield's glyph's size.
const RESTRICTED_GLYPH: gpui::Pixels = px(14.);

/// The colour of a row of git status `kind`: the theme's `vcs.*` token for
/// it, never the accent, which is the user's focus.
pub(crate) fn vcs_color(kind: ChangeKind, cx: &App) -> Hsla {
    let vcs = &cx.theme().colors.vcs;
    match kind {
        ChangeKind::Added => vcs.added,
        ChangeKind::Modified => vcs.modified,
        ChangeKind::Deleted => vcs.deleted,
        ChangeKind::Untracked => vcs.untracked,
        ChangeKind::Conflicted => vcs.conflict,
    }
}

/// A git status `kind` as a screen reader says it after a row's name: the
/// word for the letter (or a folder's dot) the row shows.
fn status_word(kind: ChangeKind) -> SharedString {
    match kind {
        ChangeKind::Added => tr!("workbench-project-status-added"),
        ChangeKind::Modified => tr!("workbench-project-status-modified"),
        ChangeKind::Deleted => tr!("workbench-project-status-deleted"),
        ChangeKind::Untracked => tr!("workbench-project-status-untracked"),
        ChangeKind::Conflicted => tr!("workbench-project-status-conflicted"),
    }
}

/// Node `id`'s place among its folder's children in `tree`, from 1, and
/// how many children that folder has: the model's, whatever rows the list
/// draws or the filter hides. `hints` keeps, per folder, where the last
/// node looked up was, so a draw's rows, which run in order, scan each
/// folder's children about once.
fn place_in_folder(
    tree: &FileTree,
    id: NodeId,
    hints: &mut HashMap<NodeId, usize>,
) -> Option<(usize, usize)> {
    let path = tree.path(id)?;
    let folder = tree.find(path.parent()?)?;
    let siblings = tree.children(folder)?;
    let hint = hints.get(&folder).map_or(0, |&at| at.min(siblings.len()));
    let at = (siblings[hint..].iter().position(|&node| node == id))
        .map(|ix| hint + ix)
        .or_else(|| siblings[..hint].iter().position(|&node| node == id))?;
    hints.insert(folder, at);
    Some((at + 1, siblings.len()))
}

/// Listed folders' [`Markers`], as of tree version `version`.
#[derive(Default)]
struct ListedMarkers {
    version: u64,
    dirs: HashMap<NodeId, Option<Markers>>,
}

/// `markers` as the icon set takes them.
fn build_files(markers: Markers) -> BuildFiles {
    let Markers {
        gradle,
        gradle_settings,
        maven,
        dotnet,
        dotnet_solution,
        cargo,
        cargo_workspace,
        npm,
        go,
        python,
        main_or_test,
    } = markers;
    BuildFiles {
        gradle,
        gradle_settings,
        maven,
        dotnet,
        dotnet_solution,
        cargo,
        cargo_workspace,
        npm,
        go,
        python,
        main_or_test,
    }
}

/// The project tree's actions, in the dock's header before ⋯ and —: `+`,
/// leftmost, opening the New menu under it ([`new_menu`]); reveal the
/// active file; and collapse every folder.
pub(crate) fn pane_actions(panel: &Entity<ProjectPanel>) -> Vec<PaneAction> {
    let reveal = REVEAL_ACTIVE;
    let collapse = "project_panel.collapse_all";
    let weak = panel.downgrade();
    let (new, new_at) = (panel.downgrade(), panel.downgrade());
    vec![
        PaneAction {
            id: NEW_BUTTON,
            icon: Icon::Plus,
            title: tr!("workbench-project-new"),
            command: None,
            // With no button to put the menu under: its first entry.
            run: Rc::new(move |window, cx| {
                (new.update(cx, |panel, cx| panel.run_op(PanelOp::NewFile, window, cx))).ok();
            }),
            anchored: Some(Rc::new(move |anchor, window, cx| {
                (new_at.update(cx, |panel, cx| panel.toggle_new_menu(anchor, window, cx))).ok();
            })),
        },
        PaneAction {
            id: "project-reveal",
            icon: Icon::Target,
            title: fe_command::l10n::command_label(reveal, ""),
            command: Some(reveal),
            run: Rc::new(move |window, cx| {
                crate::pane_toolbar::dispatch(reveal, fe_command::Source::Mouse, window, cx)
            }),
            anchored: None,
        },
        PaneAction {
            id: "project-collapse",
            icon: Icon::FoldVertical,
            title: fe_command::l10n::command_label(collapse, ""),
            command: Some(collapse),
            // As its key does, dropping a reveal still waiting for a listing.
            run: Rc::new(move |window, cx| {
                (weak.update(cx, |panel, cx| {
                    panel.run_op(PanelOp::CollapseAll, window, cx)
                }))
                .ok();
            }),
            anchored: None,
        },
    ]
}

/// The `+`'s id among the header's buttons: `icon-button:project-new`.
pub(crate) const NEW_BUTTON: &str = "project-new";

/// The sidebar's width as built. Its panels fill its column, however
/// wide it's dragged.
pub const PANEL_WIDTH: gpui::Pixels = px(240.);

/// What the panel asks of the workbench.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelEvent {
    /// A file row was double-clicked, or Enter pressed on it: it opens
    /// to stay.
    OpenFile(PathBuf),
    /// Open to the Side: the file opens in the pane right of the active
    /// one, split off if there is none.
    OpenFileToSide(PathBuf),
    /// A file row was clicked once: it opens for a look, in a preview tab
    /// that the next one replaces, if `workbench.preview_tabs` is on.
    PreviewFile(PathBuf),
    /// A new terminal is wanted in this folder.
    OpenTerminalIn(PathBuf),
    /// Find in Files is wanted limited to this folder.
    FindInFolder(PathBuf),
    /// A watcher batch came, for others that follow the disk too.
    FsChanged(Vec<FsChange>),
    /// The root opened: its tree shows.
    Opened,
    /// The panel renamed `from`, a file or a folder, to `to`, or moved it
    /// there (a paste of a cut entry): the editors
    /// of it, or of a file in it, are to take the paths `moves` planned for
    /// them before the rename ([`crate::Workbench::plan_rename`]).
    Renamed {
        from: PathBuf,
        to: PathBuf,
        moves: Vec<(gpui::Entity<fe_gpui::EditorView>, PathBuf)>,
    },
    /// The panel made these, each with whether it's a folder: a new file or
    /// folder, or a duplicate. Language servers are told
    /// (`workspace/didCreateFiles`). A failed operation sends none.
    Created(Vec<(PathBuf, bool)>),
    /// The panel moved these, each with whether it's a folder, to the
    /// Trash. Language servers are told (`workspace/didDeleteFiles`).
    Deleted(Vec<(PathBuf, bool)>),
    /// Compare with Selected or Compare Selected: `left` is to open,
    /// read-only, against `right`, two files or two folders
    /// ([`crate::Workbench::open_compare`]).
    Compare { left: PathBuf, right: PathBuf },
}

// One per panel, so its size is no concern; over the lint's limit only on
// Windows, where std's paths are a few bytes bigger.
#[cfg_attr(windows, allow(clippy::large_enum_variant))]
enum State {
    NoFolder,
    /// The root is being opened and listed in the background.
    Opening,
    Open(FileTree),
    /// The root couldn't be opened.
    /// Why, resolved as it's drawn.
    Failed(Text),
}

pub struct ProjectPanel {
    /// The root as the workbench was given it. Paths the panel hands out are
    /// under it, so they match the launch file's path.
    root: Option<PathBuf>,
    /// The window's hosts: the tree is listed, watched and changed through
    /// them.
    hosts: HostSet,
    state: State,
    /// Directories the panel shows expanded, to list again when the tree
    /// says a listing may have missed something.
    expanded: HashSet<NodeId>,
    /// Clicked directories waiting for their listing, to expand once it
    /// lands.
    expanding: HashSet<NodeId>,
    /// Directories with a listing running, and the epoch it started in.
    listing: HashMap<NodeId, u64>,
    /// Directories whose last listing failed, and the epoch it failed in.
    /// They aren't listed again until the epoch moves on, so a lasting error
    /// doesn't loop.
    failed: HashMap<NodeId, u64>,
    /// Moves on with each successful listing (it may have made others
    /// reachable or owed), watcher batch and directory click.
    epoch: u64,
    /// Moves on when the tree is opened again, so a listing that started
    /// on the old one is dropped when it lands.
    generation: u64,
    /// The primary selected row.
    selected: Option<NodeId>,
    /// The rows selected with the primary, by shift- and cmd-clicks and
    /// shift-arrows: they count only while they hold the primary and
    /// another ([`Self::several`]), so whatever selects a row of its own
    /// (the right-click menu, say) selects it alone.
    multi: HashSet<NodeId>,
    /// The row shift-clicks and shift-arrows extend the selection from,
    /// while several are selected; the primary otherwise.
    anchor: Option<NodeId>,
    /// Where the selected row was last seen, checked before searching the
    /// rows for it.
    selected_hint: usize,
    /// The file the last reveal asked for, until its row is selected or
    /// it's found not to have one.
    reveal: Option<PathBuf>,
    /// The ancestor the reveal waits to have listed.
    revealing: Option<NodeId>,
    focus: FocusHandle,
    /// The empty state's Open Folder… button's.
    open_folder_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Changed files' statuses, by path from the root.
    git_files: HashMap<PathBuf, ChangeKind>,
    /// Each folder holding changed files, by path from the root (the root
    /// itself not included), and the status it shows: the one of highest
    /// precedence beneath it.
    git_dirs: HashMap<PathBuf, ChangeKind>,
    /// Whether the root is in a git repository, as last found
    /// ([`in_git_repository`]): its rows keep the badge column for
    /// statuses to come.
    git_repo: bool,
    /// The first statuses to land with no column reserved yet, held for the
    /// frame that draws it ([`ProjectPanel::set_git_statuses`]), and whether
    /// that frame's follow-up is queued.
    git_held: Option<(HashMap<PathBuf, ChangeKind>, HashMap<PathBuf, ChangeKind>)>,
    /// The reservation a release of them is queued for, and the count of
    /// reservations begun or ended ([`ProjectPanel::reserve_column`]).
    git_held_queued: Option<u64>,
    reservation: u64,
    /// Whether a frame has drawn the column as now reserved: set as the
    /// panel renders with `git_repo`, cleared as a reservation begins.
    column_drawn: bool,
    /// Asking that again ([`ProjectPanel::recheck_repository`]).
    _repo_check: Task<()>,
    /// Asking it every so often ([`ProjectPanel::poll_repository`]).
    _repo_poll: Task<()>,
    /// Counts the asks, and statuses landing ([`ProjectPanel::ask_repository`]).
    repo_asked: u64,
    /// The newest ask settled, by its answer or by statuses landing: an
    /// answer to an older one is dropped ([`ProjectPanel::repository_found`]).
    repo_settled: u64,
    /// The name field, while a new entry or a rename is being named.
    edit: Option<ops::NameEdit>,
    /// Counts the name fields opened, so an operation's outcome finds the
    /// field it came from.
    edits: u64,
    /// Where a new entry's folder was last seen in the rows, checked
    /// before searching them for it.
    field_hint: Cell<usize>,
    /// The row ranges the last frame built: the list builds the visible
    /// rows and measures its first row twice.
    #[cfg(test)]
    built: Vec<Range<usize>>,
    /// The row the last frame drew selected.
    #[cfg(test)]
    drawn_selected: Option<usize>,
    /// Every row the last frame drew selected, the primary's included.
    #[cfg(test)]
    drawn_selection: Vec<usize>,
    /// What the panel last said to a screen reader of the selection.
    #[cfg(test)]
    announced: Option<String>,
    /// Each row the last frame built, by name, and the status it drew.
    #[cfg(test)]
    drawn_status: Vec<(String, DrawnStatus)>,
    /// The root row's text the last frame drew, if it drew one.
    #[cfg(test)]
    drawn_root: Option<String>,
    /// The root in Restricted Mode, whose row shows the shield.
    restricted: Option<Restricted>,
    /// The shield's name and tooltip the last frame drew, if it drew it.
    #[cfg(test)]
    drawn_restricted: Option<(String, String)>,
    /// Each row the last frame drew tinted as where a drop would go, by
    /// name, and whether it drew the root so.
    #[cfg(test)]
    drawn_drop: Vec<String>,
    #[cfg(test)]
    drawn_root_drop: bool,
    /// Whether the tree lists ignored entries.
    show_ignored: bool,
    /// Folders being expanded as their parents' listings land: expand
    /// all's, or those expanded before the tree was opened again.
    expansion: Option<nav::Expansion>,
    /// The panel's last word on an operation, under its rows, resolved as
    /// it's drawn.
    status: Option<Text>,
    /// The entry cut or copied, to paste.
    clipboard: clipboard::Clipboard,
    /// The entry Select for Compare remembered, by path from the root, with
    /// whether it's a folder, for Compare with Selected.
    compare: Option<(PathBuf, bool)>,
    /// Whether the menu offers the compare items: not in a remote window,
    /// whose files the compare can't read yet ([`Self::offer_compare`]).
    compare_offered: bool,
    /// The selected rows in the order they joined the selection: a row
    /// keeps its place as the primary moves, and goes when it leaves.
    /// Compare Selected's order. Stale entries are ignored.
    picked: Vec<NodeId>,
    /// The file operations to undo and redo.
    history: undo::History,
    /// Each row the last frame drew dimmed as cut, by name.
    #[cfg(test)]
    drawn_cut: Vec<String>,
    /// Each folder row the last frame built, by name, and its icon.
    #[cfg(test)]
    drawn_folders: Vec<(String, IconRef)>,
    /// The filter by name, while it's set.
    filter: Option<filter::Filter>,
    /// The right-click menu, while it's open.
    menu: Option<menu::TreeMenu>,
    /// The header's New menu, while it's open.
    new_menu: Option<new_menu::NewMenu>,
    /// Frames left before `project_panel.new_menu` opens it, with the dock
    /// just shown ([`new_menu`]).
    pending_new_menu: u8,
    /// A drag of the tree's rows, while it's under way.
    drag: Option<drag::Drag>,
    /// Where the last frame laid the panel out, for a drag.
    drag_layout: Option<drag::Layout>,
    /// Each folder's build files a probe found, for its icon and its
    /// folders'.
    markers: MarkerCache,
    /// Listed folders' build files from their entries, as of a tree
    /// version: the stand-in until a folder's probe lands.
    listed_markers: RefCell<ListedMarkers>,
    _watch: Option<Task<()>>,
    /// Its text, and its open fields' placeholders, in a new language.
    _locale: gpui::Subscription,
}

impl EventEmitter<PanelEvent> for ProjectPanel {}

/// Hands `watch`'s batches to `sender` from a thread of its own, until
/// either goes: the watch's source, returned, keeps it running while held.
/// `None`, stopping the watch, if the thread can't be started.
pub(crate) fn forward(
    watch: fe_host::Subscription<Vec<FsChange>>,
    sender: async_channel::Sender<Vec<FsChange>>,
) -> Option<Box<dyn Send>> {
    let (batches, source) = watch.into_parts();
    std::thread::Builder::new()
        .name("project-watch".into())
        .spawn(move || {
            while let Ok(batch) = batches.recv() {
                if sender.send_blocking(batch).is_err() {
                    break;
                }
            }
        })
        .inspect_err(|error| log::warn!("couldn't follow the project's changes: {error}"))
        .ok()?;
    Some(source)
}

impl ProjectPanel {
    /// A panel for `root`, on this machine, or saying no folder is open. The
    /// root is opened, listed and watched in the background; nothing touches
    /// the file system on this thread.
    pub fn new(root: Option<PathBuf>, show_ignored: bool, cx: &mut Context<Self>) -> Self {
        Self::with_hosts(root, show_ignored, crate::local_hosts(), cx)
    }

    /// [`Self::new`], with the tree opened, listed, watched and changed
    /// through `hosts`, the window's ([`FileTree::open_on`]). Bringing it
    /// up to date with a watcher batch is still fe-project's
    /// ([`FileTree::apply`]), on this machine.
    pub fn with_hosts(
        root: Option<PathBuf>,
        show_ignored: bool,
        hosts: HostSet,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self {
            state: if root.is_some() {
                State::Opening
            } else {
                State::NoFolder
            },
            root,
            hosts,
            expanded: HashSet::new(),
            expanding: HashSet::new(),
            listing: HashMap::new(),
            failed: HashMap::new(),
            epoch: 0,
            generation: 0,
            selected: None,
            multi: HashSet::new(),
            anchor: None,
            selected_hint: 0,
            reveal: None,
            revealing: None,
            focus: cx.focus_handle(),
            open_folder_focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            git_files: HashMap::new(),
            git_dirs: HashMap::new(),
            git_repo: false,
            git_held: None,
            git_held_queued: None,
            reservation: 0,
            column_drawn: false,
            _repo_check: Task::ready(()),
            _repo_poll: Task::ready(()),
            repo_asked: 0,
            repo_settled: 0,
            edit: None,
            edits: 0,
            field_hint: Cell::new(0),
            #[cfg(test)]
            built: Vec::new(),
            #[cfg(test)]
            drawn_selected: None,
            #[cfg(test)]
            drawn_selection: Vec::new(),
            #[cfg(test)]
            announced: None,
            #[cfg(test)]
            drawn_status: Vec::new(),
            #[cfg(test)]
            drawn_root: None,
            restricted: None,
            #[cfg(test)]
            drawn_restricted: None,
            #[cfg(test)]
            drawn_drop: Vec::new(),
            #[cfg(test)]
            drawn_root_drop: false,
            show_ignored,
            expansion: None,
            status: None,
            clipboard: clipboard::Clipboard::default(),
            compare: None,
            compare_offered: true,
            picked: Vec::new(),
            history: undo::History::default(),
            #[cfg(test)]
            drawn_cut: Vec::new(),
            #[cfg(test)]
            drawn_folders: Vec::new(),
            filter: None,
            menu: None,
            new_menu: None,
            pending_new_menu: 0,
            drag: None,
            drag_layout: None,
            markers: MarkerCache::default(),
            listed_markers: RefCell::default(),
            _watch: None,
            _locale: cx.observe_global::<kiln_platform::locale::ActiveLocale>(Self::follow_locale),
        };
        panel.start(show_ignored, cx);
        panel
    }

    /// Opens, lists and watches the root in the background, listing ignored
    /// entries too if `show_ignored`; the tree it replaces, if any, goes.
    fn start(&mut self, show_ignored: bool, cx: &mut Context<Self>) {
        let options = TreeOptions { show_ignored };
        let fs = self.hosts.fs.clone();
        // The answer comes with the tree.
        let asked = self.ask_repository();
        let watch = self.root.clone().map(|root| {
            self.follow_root(
                root.clone(),
                move || {
                    let repo = in_git_repository(&root, &*fs);
                    (FileTree::open_on(&root, options, &*fs), repo)
                },
                move |panel, (tree, repo), cx| {
                    panel.repository_found(asked, repo, cx);
                    panel.opened(tree, cx);
                },
                cx,
            )
        });
        self.state = if self.root.is_some() {
            State::Opening
        } else {
            State::NoFolder
        };
        self._watch = watch;
        self._repo_poll = self.poll_repository(cx);
    }

    /// Stops asking whether the root is in a repository
    /// ([`Self::poll_repository`]): a remote window's test whose link is
    /// down runs background work on its own thread, where the poll's stat,
    /// waiting for the link to come back, would hold it.
    #[cfg(all(test, unix))]
    pub(crate) fn stop_polling_repository(&mut self) {
        self._repo_poll = Task::ready(());
    }

    /// The host's session started afresh (a remote window's Reconnect once
    /// its grace was over, D § 7): the old session's watch went with it,
    /// and what changed meanwhile isn't known. Watches the root again and
    /// lists the folders shown again, keeping what's expanded and
    /// selected; a tree that never opened opens again.
    #[cfg(unix)]
    pub(crate) fn relist(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if !matches!(self.state, State::Open(_)) {
            self.reopen(cx);
            return;
        }
        let watch = self.follow_root(
            root,
            || (),
            |panel, (), cx| panel.apply_fs_changes(&[FsChange::Rescan], cx),
            cx,
        );
        self._watch = Some(watch);
    }

    /// Watches `root` through the window's hosts, then, in the background,
    /// runs `then`, whose answer `landed` takes here: watching first, so
    /// a change made meanwhile still arrives. Each batch of changes is
    /// applied after it, until the task returned is dropped.
    fn follow_root<T: Send + 'static>(
        &self,
        root: PathBuf,
        then: impl FnOnce() -> T + Send + 'static,
        landed: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        // `cx.is_test()` also covers other crates' tests, where `cfg!(test)` is off.
        let in_tests = cfg!(test) || cx.is_test();
        let host = self.hosts.watch.clone();
        let (sender, batches) = async_channel::unbounded::<Vec<FsChange>>();
        let watched = cx.background_spawn(async move {
            // Not in tests, which hand batches to `apply_fs_changes`:
            // GPUI's test scheduler rejects wakeups from the watcher's
            // thread.
            let watcher = if in_tests {
                drop(sender);
                None
            } else {
                (host.watch(&root))
                    .inspect_err(|error| {
                        log::warn!("{} won't update on changes: {error}", root.display())
                    })
                    .ok()
                    .and_then(|watch| forward(watch, sender))
            };
            (then(), watcher)
        });
        cx.spawn(async move |this, cx| {
            let (answer, _watcher) = watched.await;
            if (this.update(cx, |panel, cx| landed(panel, answer, cx))).is_err() {
                return;
            }
            while let Ok(mut changes) = batches.recv().await {
                while let Ok(more) = batches.try_recv() {
                    changes.extend(more);
                }
                let applied = this.update(cx, |panel, cx| panel.apply_fs_changes(&changes, cx));
                if applied.is_err() {
                    break;
                }
            }
        })
    }

    /// Asks every [`REPOSITORY_POLL`], while no statuses show, whether the
    /// root is in a git repository: one made or removed above it changes
    /// nothing the watcher sees, and its column should be there (or gone)
    /// before any status lands. A host that can't be asked about the root
    /// just now changes nothing.
    fn poll_repository(&self, cx: &mut Context<Self>) -> Task<()> {
        let Some(root) = self.root.clone() else {
            return Task::ready(());
        };
        let fs = self.hosts.fs.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REPOSITORY_POLL).await;
                let asked = this.update(cx, |panel, _| {
                    let quiet = matches!(panel.state, State::Open(_)) && panel.git_files.is_empty();
                    quiet.then(|| panel.ask_repository())
                });
                let Ok(asked) = asked else {
                    return;
                };
                let Some(asked) = asked else {
                    continue;
                };
                let (root, fs) = (root.clone(), fs.clone());
                let found = cx.background_spawn(async move {
                    let there = matches!(fs.stat(&root), Ok(Some(_)));
                    there.then(|| in_git_repository(&root, &*fs))
                });
                let Some(repo) = found.await else {
                    continue;
                };
                let taken = this.update(cx, |panel, cx| panel.repository_found(asked, repo, cx));
                if taken.is_err() {
                    return;
                }
            }
        })
    }

    /// Draws its text, resolved as it's drawn, in the language just chosen,
    /// with the placeholders of the name field and the filter's box.
    fn follow_locale(&mut self, cx: &mut Context<Self>) {
        let inputs = (self.edit.as_ref().map(ops::NameEdit::input))
            .into_iter()
            .chain(self.filter_input());
        for input in inputs.collect::<Vec<_>>() {
            input.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    /// The words it shows now, in the active locale, by what shows them:
    /// `message` in place of the rows, `status` under them, and while open
    /// the name field's `name-placeholder` and `name-error` and the filter
    /// box's `filter-placeholder`. For tests outside the crate.
    #[doc(hidden)]
    pub fn shown_words(&self, cx: &App) -> Vec<(&'static str, String)> {
        let message = match &self.state {
            State::NoFolder => Some(tr!("workbench-project-no-folder")),
            State::Failed(message) => Some(message.resolve()),
            State::Open(_) if self.filtered().is_some_and(|view| view.is_empty()) => {
                Some(filter::no_matches())
            }
            State::Open(_) | State::Opening => None,
        };
        let edit = self.edit.as_ref();
        let words = [
            ("message", message),
            ("status", self.status.as_ref().map(Text::resolve)),
            (
                "name-placeholder",
                edit.map(|edit| edit.input().read(cx).placeholder_text()),
            ),
            ("name-error", edit.and_then(ops::NameEdit::error)),
            (
                "filter-placeholder",
                (self.filter_input()).map(|input| input.read(cx).placeholder_text()),
            ),
        ];
        (words.into_iter())
            .filter_map(|(what, words)| Some((what, words?.to_string())))
            .collect()
    }

    /// Whether the tree lists ignored entries.
    pub(crate) fn lists_ignored(&self) -> bool {
        self.show_ignored
    }

    /// Lists ignored entries too, or stops, by opening the tree again.
    pub(crate) fn set_show_ignored(&mut self, show_ignored: bool, cx: &mut Context<Self>) {
        if self.show_ignored == show_ignored {
            return;
        }
        self.show_ignored = show_ignored;
        self.reopen(cx);
    }

    /// Opens the tree again, as [`Self::new`] first did.
    fn reopen(&mut self, cx: &mut Context<Self>) {
        self.expansion = None;
        self.status = None;
        // The new tree numbers its nodes afresh, so what the old ids named
        // goes; a pending reveal is by path and carries over.
        self.generation += 1;
        self.expanded.clear();
        self.expanding.clear();
        self.listing.clear();
        self.failed.clear();
        self.selected = None;
        self.select_one();
        self.selected_hint = 0;
        self.revealing = None;
        self.edit = None;
        self.filter = None;
        self.menu = None;
        self.new_menu = None;
        self.clip_reopened();
        self.start(self.show_ignored, cx);
        cx.notify();
    }

    pub fn tree(&self) -> Option<&FileTree> {
        match &self.state {
            State::Open(tree) => Some(tree),
            _ => None,
        }
    }

    fn opened(&mut self, tree: io::Result<FileTree>, cx: &mut Context<Self>) {
        self.markers.clear();
        self.listed_markers.take();
        self.state = match tree {
            Ok(tree) => {
                cx.emit(PanelEvent::Opened);
                State::Open(tree)
            }
            Err(error) => {
                let root = self.root.as_deref().unwrap_or(Path::new(""));
                log::error!("cannot open {}: {error}", root.display());
                let path = root.display().to_string();
                let toast = tr!("workbench-project-cant-open-folder", path = &path);
                toast::show(cx, Toast::error(toast).detail(error.to_string()));
                let error = error.to_string();
                State::Failed(text!(
                    "workbench-project-cannot-open",
                    path = path,
                    error = error
                ))
            }
        };
        // The entry to paste may be gone from the tree just opened.
        self.drop_gone_clip(cx);
        self.advance_reveal(cx);
        self.advance_expansion(cx);
        cx.notify();
    }

    /// Shows `statuses`, each a changed file's path from the root and its
    /// status, in place of those before: on the file's row, and on each
    /// folder above it, which shows the status of highest precedence
    /// beneath it (conflicted, modified, deleted, added, then untracked).
    /// A deleted file has no row, but its folders show it.
    pub fn set_git_statuses(
        &mut self,
        statuses: impl IntoIterator<Item = (PathBuf, ChangeKind)>,
        cx: &mut Context<Self>,
    ) {
        let mut files = HashMap::new();
        let mut dirs: HashMap<PathBuf, ChangeKind> = HashMap::new();
        for (path, kind) in statuses {
            for dir in path.ancestors().skip(1) {
                if dir.as_os_str().is_empty() {
                    break;
                }
                let shown = dirs.entry(dir.to_owned()).or_insert(kind);
                if precedence(*shown) > precedence(kind) {
                    // Its folders show this or higher already.
                    break;
                }
                *shown = kind;
            }
            let shown = files.entry(path).or_insert(kind);
            *shown = std::cmp::max_by_key(*shown, kind, |kind| precedence(*kind));
        }
        // Statuses say git found a repository: the column comes with them,
        // in the same frame, and no answer asked before them undoes it.
        // None says it may be gone, or be one just made above the root:
        // asked again, the answer still to come with the tree standing
        // until this one's in.
        self.git_held = None;
        if !files.is_empty() {
            self.repo_settled = self.ask_repository();
            self.reserve_column(true);
            if !self.column_drawn {
                // The column first, drawn on its own: the statuses are held
                // for the frame after, so a name moves with the column and
                // never as the statuses land.
                self.git_held = Some((files, dirs));
                cx.notify();
                return;
            }
        } else {
            self.recheck_repository(cx);
        }
        if files != self.git_files || dirs != self.git_dirs {
            self.git_files = files;
            self.git_dirs = dirs;
            cx.notify();
        }
    }

    /// Sets whether the root's rows keep the badge column. A reservation
    /// that begins has not been drawn.
    fn reserve_column(&mut self, repo: bool) {
        if repo && !self.git_repo {
            self.column_drawn = false;
        }
        if repo != self.git_repo {
            self.reservation += 1;
        }
        self.git_repo = repo;
    }

    /// Shows the statuses held for the column's frame.
    /// A release queued for an older reservation publishes nothing.
    fn show_held_statuses(&mut self, reservation: u64, cx: &mut Context<Self>) {
        if reservation != self.reservation || !self.column_drawn {
            return;
        }
        self.git_held_queued = None;
        if let Some((files, dirs)) = self.git_held.take() {
            self.git_files = files;
            self.git_dirs = dirs;
            cx.notify();
        }
    }

    /// Asks again, in the background, whether the root is in a git
    /// repository, one having been made or removed in it or above it: its
    /// rows keep the badge column, or don't, once that's known. An answer
    /// still to come is dropped.
    fn recheck_repository(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let fs = self.hosts.fs.clone();
        let asked = self.ask_repository();
        let found = cx.background_spawn(async move { in_git_repository(&root, &*fs) });
        self._repo_check = cx.spawn(async move |this, cx| {
            let repo = found.await;
            this.update(cx, |panel, cx| panel.repository_found(asked, repo, cx))
                .ok();
        });
    }

    /// Starts an ask of whether the root is in a repository, dropping any
    /// recheck still out (not the tree's opening ask): its number.
    fn ask_repository(&mut self) -> u64 {
        self._repo_check = Task::ready(());
        self.repo_asked += 1;
        self.repo_asked
    }

    /// Takes `repo`, the answer to ask `asked`, unless a newer ask has been
    /// answered or statuses have landed since it was asked; an answer
    /// with a newer one still out is taken till that one comes, so the
    /// tree opens with its own. While statuses show, the root is in a
    /// repository whatever the answer: a badge never shows without the
    /// column.
    fn repository_found(&mut self, asked: u64, repo: bool, cx: &mut Context<Self>) {
        if asked <= self.repo_settled {
            return;
        }
        self.repo_settled = asked;
        // Statuses showing or held say there's a repository whatever the
        // answer: a badge never shows without the column.
        let repo = repo || !self.git_files.is_empty() || self.git_held.is_some();
        if self.git_repo != repo {
            self.reserve_column(repo);
            cx.notify();
        }
    }

    /// Brings the tree up to date with a batch from the file watcher, then
    /// lists again any shown directory it says may have missed something.
    pub fn apply_fs_changes(&mut self, changes: &[FsChange], cx: &mut Context<Self>) {
        // Asked before the change goes out: the status refresh it starts
        // takes a process, the answer a few stats, so the column is there
        // before statuses are, though a repository made above the root
        // changes nothing the watcher sees. While no statuses show, any
        // change asks; with them, the repository's own marker does.
        if let Some(root) = &self.root {
            let marker = root.join(".git");
            let touches = |change: &FsChange| match change {
                FsChange::Path(path) => path.starts_with(&marker) || path == root,
                FsChange::Rescan => true,
            };
            if self.git_files.is_empty() || changes.iter().any(touches) {
                self.recheck_repository(cx);
            }
        }
        cx.emit(PanelEvent::FsChanged(changes.to_vec()));
        // A folder's build files may change with no change to the tree's
        // rows (in a folder not listed, or a `Cargo.toml`'s text): what's
        // forgotten is drawn again, and probed again as it's drawn.
        if self.markers.apply(changes) {
            cx.notify();
        }
        let State::Open(tree) = &mut self.state else {
            return;
        };
        let version = tree.version();
        let selected = Self::index_of(tree, self.selected, self.selected_hint);
        tree.apply(changes);
        let changed = tree.version() != version;
        self.removed(selected, cx);
        self.drop_gone_clip(cx);
        // Something changed, so failed listings may succeed now.
        self.epoch += 1;
        if changed {
            cx.notify();
        }
        self.reconcile(cx);
        self.advance_reveal(cx);
        self.advance_expansion(cx);
        self.refilter(cx);
    }

    /// Forgets nodes the tree removed (a watcher batch or a listing can).
    /// If the selected one went, selects the row now at its index,
    /// `selected`, clamped to the last row: in a filtered list the nearest
    /// match, or none with none left.
    fn removed(&mut self, selected: Option<usize>, cx: &mut Context<Self>) {
        // The menu goes with its row.
        self.close_gone_menu(cx);
        let State::Open(tree) = &self.state else {
            return;
        };
        let live = |id: &NodeId| tree.row(*id).is_some() || *id == tree.root();
        self.expanded.retain(live);
        self.expanding.retain(live);
        self.multi.retain(live);
        self.picked.retain(live);
        if self.anchor.is_some_and(|id| !live(&id)) {
            self.anchor = None;
        }
        if self.edit.as_ref().is_some_and(|edit| !live(&edit.node)) {
            // What it named went: so does the field.
            self.edit = None;
            cx.notify();
        }
        if !self.selected.is_some_and(|id| !live(&id)) {
            return;
        }
        let last = tree.row_count().checked_sub(1);
        self.selected = None;
        let near = selected
            .zip(last)
            .and_then(|(ix, last)| self.nearest_match(ix.min(last)));
        if let Some(ix) = near {
            self.select_row(ix, cx);
        }
    }

    /// Row `id`'s index, if it's shown: `hint` if it's there.
    fn index_of(tree: &FileTree, id: Option<NodeId>, hint: usize) -> Option<usize> {
        let id = id?;
        if tree
            .rows(hint..hint + 1)
            .next()
            .is_some_and(|row| row.id == id)
        {
            return Some(hint);
        }
        tree.rows(0..tree.row_count()).position(|row| row.id == id)
    }

    /// The selected row's index, if it's shown, and the filter doesn't
    /// hide it: what acts on the selection acts on a row the list shows.
    fn selected_index(&self) -> Option<usize> {
        let ix = Self::index_of(self.tree()?, self.selected, self.selected_hint)?;
        self.shows(ix).then_some(ix)
    }

    /// Selects row `ix` alone and scrolls it into view.
    fn select_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.make_primary(ix, cx) {
            self.select_one();
        }
    }

    /// Makes row `ix` the primary selected row, keeping the others, and
    /// scrolls it into view. Whether there's such a row.
    fn make_primary(&mut self, ix: usize, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.tree().and_then(|tree| tree.rows(ix..ix + 1).next()) else {
            return false;
        };
        let id = row.id;
        self.selected = Some(id);
        if !self.picked.contains(&id) {
            self.picked.push(id);
        }
        self.selected_hint = ix;
        self.scroll
            .scroll_to_item(self.list_pos(ix), ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    /// Selects the first row, or the last, for vim's `gg` and `G`: the
    /// first or last match in a filtered list.
    fn select_end(&mut self, last: bool, cx: &mut Context<Self>) {
        if let Some(found) = self.end_match(last) {
            if let Some(ix) = found {
                self.select_row(ix, cx);
            }
            return;
        }
        let Some(count) = self
            .tree()
            .map(FileTree::row_count)
            .filter(|&count| count > 0)
        else {
            return;
        };
        self.select_row(if last { count - 1 } else { 0 }, cx);
    }

    /// Up and Down: moves the selection by `delta` rows, clamped, or
    /// selects the first row if none is. In a filtered list it moves to
    /// the next or previous match ([`Self::step_match`]).
    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(found) = self.step_match(delta) {
            if let Some(ix) = found {
                self.select_row(ix, cx);
            }
            return;
        }
        let Some(last) = self.tree().and_then(|tree| tree.row_count().checked_sub(1)) else {
            return;
        };
        let ix = match self.selected_index() {
            Some(ix) => ix.saturating_add_signed(delta).min(last),
            None => 0,
        };
        self.select_row(ix, cx);
    }

    /// Left: collapses the selected directory if it's expanded, and
    /// otherwise selects its parent, if that's a row, no longer expanding
    /// the directory once listed.
    fn collapse_or_parent(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_index() else {
            return;
        };
        let State::Open(tree) = &mut self.state else {
            return;
        };
        let row = tree
            .rows(ix..ix + 1)
            .next()
            .expect("the selection is shown");
        let (id, depth) = (row.id, row.depth);
        if row.expanded {
            tree.collapse(id);
            self.expanded.remove(&id);
            cx.notify();
        } else if depth > 0 {
            self.expanding.remove(&id);
            // The parent is the nearest row above that is less deep.
            let parent = (0..ix)
                .rev()
                .find(|&above| tree.rows(above..above + 1).any(|row| row.depth < depth));
            if let Some(parent) = parent {
                self.select_row(parent, cx);
            }
        }
    }

    /// Right: expands the selected directory if it's collapsed, as a click
    /// does, and otherwise selects its first child the list shows, if it
    /// has one.
    fn expand_or_first_child(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_index() else {
            return;
        };
        let Some(tree) = self.tree() else {
            return;
        };
        let row = tree
            .rows(ix..ix + 1)
            .next()
            .expect("the selection is shown");
        if row.kind != EntryKind::Dir {
            return;
        }
        let id = row.id;
        if row.expanded {
            let depth = row.depth;
            let child = self.next_shown(ix).filter(|&child| {
                (tree.rows(child..child + 1).next()).is_some_and(|child| child.depth > depth)
            });
            if let Some(child) = child {
                self.select_row(child, cx);
            }
        } else if !self.expanding.contains(&id) {
            self.click(id, cx);
        }
    }

    /// Enter, and vim's `l` and `o`: opens the selected file, or toggles
    /// the selected directory, as a click does.
    /// Opens the selected file in the pane to the right; a folder does
    /// nothing.
    fn open_selected_to_side(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_index().and(self.selected) else {
            return;
        };
        let is_file = (self.tree())
            .and_then(|tree| tree.row(id))
            .is_some_and(|row| row.kind != EntryKind::Dir);
        if let Some(path) = self.shown_path(id).filter(|_| is_file) {
            cx.emit(PanelEvent::OpenFileToSide(path));
        }
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_index().and(self.selected) {
            self.click(id, cx);
        }
    }

    /// Selects `path`'s row, expanding each collapsed ancestor from the root
    /// down, without moving focus. Unlisted ancestors are listed off the
    /// main thread, one at a time; none is expanded until the file's row is
    /// found, so a file outside the root, or one the tree hides (it's
    /// ignored, say), expands nothing. A file with no row yet (not created,
    /// or its watcher event not in) reveals nothing either. A later reveal
    /// replaces this one, and moving the selection drops it.
    pub fn reveal(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.reveal = Some(path);
        self.revealing = None;
        self.advance_reveal(cx);
    }

    /// Takes the pending reveal as far as what's listed allows: down to the
    /// first ancestor that wants a listing, which it starts, or to the row,
    /// which it shows and selects.
    fn advance_reveal(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.reveal.clone() else {
            return;
        };
        let State::Open(tree) = &mut self.state else {
            return;
        };
        let rel = self
            .root
            .as_deref()
            .and_then(|root| path.strip_prefix(root).ok())
            .or_else(|| path.strip_prefix(tree.root_path()).ok());
        let Some(rel) = rel.filter(|rel| !rel.as_os_str().is_empty()) else {
            return self.cancel_reveal();
        };
        let mut chain = Vec::new();
        let mut at = tree.root();
        for component in rel.components() {
            let Component::Normal(name) = component else {
                return self.cancel_reveal();
            };
            if tree.listing(at).is_some() {
                // Unlisted, or owing a listing: wait for it, unless the last
                // failed and nothing changed since.
                if self.failed.get(&at) == Some(&self.epoch) {
                    return self.cancel_reveal();
                }
                self.revealing = Some(at);
                return self.reconcile(cx);
            }
            let child = tree.children(at).and_then(|children| {
                children
                    .iter()
                    .copied()
                    .find(|&child| tree.row(child).is_some_and(|row| row.name == name))
            });
            let Some(child) = child else {
                return self.cancel_reveal();
            };
            chain.push(child);
            at = child;
        }
        let file = chain.pop().expect("the path has a component");
        for dir in chain {
            // Listed, so this does no IO.
            tree.expand(dir);
            self.expanded.insert(dir);
            self.expanding.remove(&dir);
        }
        self.cancel_reveal();
        self.selected = Some(file);
        self.select_one();
        match self.selected_index() {
            Some(ix) => self.select_row(ix, cx),
            // The filter hides it: the line above the rows says so.
            None => self.revealed_hidden(file),
        }
        cx.notify();
    }

    /// Drops the pending reveal, if any.
    pub(crate) fn cancel_reveal(&mut self) {
        self.reveal = None;
        self.revealing = None;
    }

    /// What clicking a row does: it's selected, and a directory expands
    /// once listed (or collapses, or stops waiting to expand); a file opens.
    fn click(&mut self, id: NodeId, cx: &mut Context<Self>) {
        self.click_row(id, false, cx);
    }

    /// A mouse click on a row: [`ProjectPanel::click`], but a file's first
    /// click opens it for a look, in a preview tab, and the second of a
    /// double-click keeps it.
    /// With shift held it extends the selection to the row instead, and
    /// with cmd (ctrl off macOS) it selects the row too, or no longer
    /// ([`Self::extend_to`], [`Self::toggle_selected`]): neither opens a
    /// file or toggles a folder.
    fn clicked(&mut self, id: NodeId, event: &gpui::ClickEvent, cx: &mut Context<Self>) {
        let modifiers = event.modifiers();
        if modifiers.shift || modifiers.secondary() {
            self.cancel_reveal();
            let Some(ix) = self
                .tree()
                .and_then(|tree| Self::index_of(tree, Some(id), 0))
            else {
                return;
            };
            if modifiers.shift {
                return self.extend_to(ix, cx);
            }
            return self.toggle_selected(ix, cx);
        }
        // A plain click selects its row alone.
        self.multi.clear();
        self.anchor = Some(id);
        self.click_row(id, event.click_count() == 1, cx);
    }

    fn click_row(&mut self, id: NodeId, preview: bool, cx: &mut Context<Self>) {
        self.cancel_reveal();
        let State::Open(tree) = &mut self.state else {
            return;
        };
        let Some(row) = tree.row(id) else {
            return;
        };
        self.selected = Some(id);
        if row.kind == EntryKind::Dir {
            if row.expanded {
                tree.collapse(id);
                self.expanded.remove(&id);
            } else if !self.expanding.remove(&id) {
                self.expanding.insert(id);
                // Retries failed listings, the root's included.
                self.epoch += 1;
                self.reconcile(cx);
            }
            cx.notify();
            return;
        }
        if let Some(path) = self.shown_path(id) {
            cx.emit(if preview {
                PanelEvent::PreviewFile(path)
            } else {
                PanelEvent::OpenFile(path)
            });
        }
        cx.notify();
    }

    /// Node `id`'s path as the panel hands paths out: under the root as the
    /// workbench gave it. `None` for the root itself.
    fn shown_path(&self, id: NodeId) -> Option<PathBuf> {
        let tree = self.tree()?;
        let path = tree.path(id)?;
        let rel = path.strip_prefix(tree.root_path()).ok()?;
        if rel.as_os_str().is_empty() {
            return None;
        }
        Some(self.root.as_ref()?.join(rel))
    }

    /// Lists in the background each directory shown, waiting to expand or
    /// waited on by a reveal that the tree wants listed (a result can make
    /// others than its own directory owe a listing), unless one is running
    /// or its last failed.
    /// Expands those waiting that need none.
    fn reconcile(&mut self, cx: &mut Context<Self>) {
        let State::Open(tree) = &mut self.state else {
            return;
        };
        let dirs: Vec<NodeId> = [tree.root()]
            .into_iter()
            .chain(self.expanded.iter().copied())
            .chain(self.expanding.iter().copied())
            .chain(self.revealing)
            .collect();
        for dir in dirs {
            let Some(listing) = tree.listing(dir) else {
                if self.expanding.remove(&dir) {
                    // Listed already, so this does no IO.
                    tree.expand(dir);
                    self.expanded.insert(dir);
                    cx.notify();
                }
                continue;
            };
            if self.failed.get(&dir) == Some(&self.epoch) || self.listing.contains_key(&dir) {
                continue;
            }
            self.listing.insert(dir, self.epoch);
            let host = self.hosts.fs.clone();
            let listed = cx.background_spawn(async move { listing.run_on(&*host) });
            let generation = self.generation;
            cx.spawn(async move |this, cx| {
                let listed = listed.await;
                this.update(cx, |panel, cx| {
                    if panel.generation == generation {
                        panel.listed(dir, listed, cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// Stores a listing's result, then reconciles.
    pub(crate) fn listed(&mut self, dir: NodeId, listed: Listed, cx: &mut Context<Self>) {
        let started = self.listing.remove(&dir);
        let State::Open(tree) = &mut self.state else {
            return;
        };
        let failed = listed.result().is_err();
        let selected = Self::index_of(tree, self.selected, self.selected_hint);
        tree.fill(dir, listed);
        self.removed(selected, cx);
        self.drop_gone_clip(cx);
        if !failed {
            self.epoch += 1;
        } else if started == Some(self.epoch) {
            // Nothing changed while it ran, so the failure is current: the
            // row shows it until a change or a click retries.
            self.failed.insert(dir, self.epoch);
            self.expanding.remove(&dir);
        }
        // Otherwise it may be stale: reconciling retries it.
        cx.notify();
        self.reconcile(cx);
        self.advance_reveal(cx);
        self.advance_expansion(cx);
        self.refilter(cx);
    }

    /// Runs a panel command; others go on to the workbench. While the name
    /// field or the filter's box has focus, it takes the keys
    /// ([`Self::run_in_field`], [`Self::run_in_filter`]).
    fn on_run_command(&mut self, run: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        // In the name field and the filter's box, undo and redo are the
        // box's own, of its text: never the tree's file operations.
        if self.field_focused(window, cx) || self.filter_focused(window, cx) {
            let action: Option<Box<dyn gpui::Action>> = match op(run, cx) {
                Some(PanelOp::Undo) => Some(Box::new(fe_ui::text_field::Undo)),
                Some(PanelOp::Redo) => Some(Box::new(fe_ui::text_field::Redo)),
                _ => None,
            };
            if let Some(action) = action {
                return window.dispatch_action(action, cx);
            }
        }
        if self.field_focused(window, cx) {
            return self.run_in_field(run, window, cx);
        }
        if self.filter_focused(window, cx) {
            return self.run_in_filter(run, window, cx);
        }
        match op(run, cx) {
            Some(op) => self.run_op(op, window, cx),
            None => cx.propagate(),
        }
    }

    /// Does `op`, from a key, a command or a button in the dock's header.
    pub(crate) fn run_op(&mut self, op: PanelOp, window: &mut Window, cx: &mut Context<Self>) {
        // The user moved on. Toggling ignored entries carries a pending
        // reveal over to the new tree.
        if op != PanelOp::ToggleIgnored {
            self.cancel_reveal();
        }
        self.close_menu(cx);
        // Moving the selection, or opening or toggling the primary's row
        // as a click does, selects it alone first.
        use PanelOp::*;
        let moves = matches!(
            op,
            SelectPrev
                | SelectNext
                | SelectFirst
                | SelectLast
                | CollapseOrParent
                | ExpandOrFirstChild
                | Open
                | OpenToSide
                | Toggle
        );
        if moves && self.several() {
            // Redrawn even if the move goes nowhere (Left on a root-level
            // row, say): the other rows are no longer selected.
            self.select_one();
            cx.notify();
        } else if moves {
            self.select_one();
        }
        match op {
            PanelOp::SelectPrev => self.move_selection(-1, cx),
            PanelOp::SelectNext => self.move_selection(1, cx),
            PanelOp::CollapseOrParent => self.collapse_or_parent(cx),
            PanelOp::ExpandOrFirstChild => self.expand_or_first_child(cx),
            PanelOp::Open | PanelOp::Toggle => self.open_selected(cx),
            PanelOp::OpenToSide => self.open_selected_to_side(cx),
            PanelOp::SelectFirst => self.select_end(false, cx),
            PanelOp::SelectLast => self.select_end(true, cx),
            PanelOp::NewFile => self.start_edit(EditKind::NewFile, window, cx),
            PanelOp::NewFolder => self.start_edit(EditKind::NewFolder, window, cx),
            PanelOp::Rename => self.start_edit(EditKind::Rename, window, cx),
            PanelOp::Delete => self.delete_selected(window, cx),
            PanelOp::Duplicate => self.duplicate_selected(window, cx),
            PanelOp::CopyPath => self.copy_path(false, cx),
            PanelOp::CopyRelativePath => self.copy_path(true, cx),
            PanelOp::RevealInOs | PanelOp::OpenInTerminal | PanelOp::FindInFolder => {
                self.run_os_op(op, cx)
            }
            PanelOp::ExpandAll => self.expand_all(cx),
            PanelOp::CollapseAll => self.collapse_all(cx),
            PanelOp::ToggleIgnored => {
                // The new tree's rows are other nodes: the filter goes
                // first, so what's expanded carries over as it was.
                self.clear_filter(window, cx);
                self.toggle_ignored(cx)
            }
            PanelOp::Refresh => self.refresh(cx),
            PanelOp::Cut => self.clip(clipboard::ClipKind::Cut, cx),
            PanelOp::Copy => self.clip(clipboard::ClipKind::Copy, cx),
            PanelOp::Paste => self.paste(window, cx),
            PanelOp::Filter => self.start_filter(window, cx),
            PanelOp::ClearFilter => self.clear_filter(window, cx),
            PanelOp::Undo => self.revert(undo::Way::Undo, window, cx),
            PanelOp::Redo => self.revert(undo::Way::Redo, window, cx),
            PanelOp::SelectForCompare => self.select_for_compare(),
            PanelOp::CompareWithSelected => self.compare_with_selected(cx),
            PanelOp::CompareSelected => self.compare_selected(cx),
        }
        if matches!(op, PanelOp::NewFile | PanelOp::NewFolder | PanelOp::Rename) {
            self.scroll_to_field();
        }
    }

    /// The list's rows in `range`: the tree's, or those the filter shows,
    /// with the name field in place of the row being renamed or as a row of
    /// its own for a new entry ([`Self::list_field`]).
    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let State::Open(tree) = &self.state else {
            return Vec::new();
        };
        let focused = self.focus.contains_focused(window, cx);
        #[cfg(test)]
        self.built.push(range.clone());
        let git = !self.git_files.is_empty() || !self.git_dirs.is_empty();
        let field = self.list_field();
        let renaming = (self.edit.as_ref())
            .filter(|edit| edit.kind == EditKind::Rename)
            .map(|edit| edit.node);
        // The rows the list's range shows: those after a new entry's field
        // are one further down the list.
        let row_ix = |ix: usize| match field {
            Some((at, _)) if ix > at => ix - 1,
            _ => ix,
        };
        let shown = self.list_rows(row_ix(range.start)..row_ix(range.end));
        #[cfg(test)]
        let mut drawn = Vec::new();
        let mut seen = None;
        let cut = self.cut_nodes();
        #[cfg(test)]
        let mut drawn_cut = Vec::new();
        let theme = fe_ui::ui_theme(cx);
        let mut places = HashMap::new();
        let weak = cx.entity().downgrade();
        let several = self.several();
        // What dragging one of the selected rows carries.
        let selection = several.then(|| self.dragged_selection());
        // The folder a drop would go in, whose rows are tinted: the root's
        // is the whole list's.
        let drop_target = (self.drop_target())
            .filter(|&dir| dir != tree.root())
            .and_then(|dir| tree.path(dir));
        #[cfg(test)]
        let mut drawn_selection = Vec::new();
        #[cfg(test)]
        let mut drawn_drop = Vec::new();
        // Folders whose build files a probe is to find.
        let mut probes = Vec::new();
        #[cfg(test)]
        let mut drawn_folders = Vec::new();
        let mut rows: Vec<gpui::AnyElement> = (shown.into_iter())
            .filter_map(|ix| Some((tree.rows(ix..ix + 1).next()?, ix)))
            .map(|(row, ix)| {
                let id = row.id;
                let primary = self.selected == Some(id);
                if primary {
                    seen = Some(ix);
                }
                let selected = primary || several && self.multi.contains(&id);
                #[cfg(test)]
                if selected {
                    drawn_selection.push(ix);
                }
                let name = row.name.to_string_lossy();
                let icon = match row.kind {
                    EntryKind::Dir => {
                        let (icon, wanted) = self.folder_icon(tree, id, &name, row.expanded);
                        probes.extend(wanted);
                        #[cfg(test)]
                        drawn_folders.push((name.clone().into_owned(), icon.clone()));
                        icon
                    }
                    EntryKind::Symlink => Icon::FileSymlink.into(),
                    EntryKind::File => file_icon_ref(&name),
                };
                if renaming == Some(id) {
                    return self.render_field(row.depth, icon, cx);
                }
                let mut element = TreeRow::new(("row", ix), name.into_owned(), &theme)
                    .depth(row.depth)
                    .icon(icon)
                    .focused(focused)
                    // A cut row is dimmed as an ignored one is.
                    .ignored(row.ignored || cut.contains(&id))
                    .error(row.error.is_some())
                    .selected(selected)
                    .active(primary)
                    .drop_target(
                        (drop_target.as_ref()).is_some_and(|dir| {
                            tree.path(id).is_some_and(|path| path.starts_with(dir))
                        }),
                    )
                    .reserve_badge(self.git_repo)
                    .on_click(cx.listener(move |panel, event, _, cx| panel.clicked(id, event, cx)))
                    .on_secondary_click({
                        let panel = weak.clone();
                        move |position, window, cx| {
                            (panel.update(cx, |panel, cx| {
                                panel.open_menu(Some(id), position, window, cx)
                            }))
                            .ok();
                        }
                    });
                if row.kind == EntryKind::Dir {
                    element = element.directory(row.expanded);
                }
                if let Some((dragged, ghost)) = self.dragged(id, selected, selection.as_ref(), cx) {
                    let panel = weak.clone();
                    element = element
                        .on_drag(dragged, ghost, move |dragged, window, cx| {
                            (panel.update(cx, |panel, cx| panel.drag_started(dragged, window, cx)))
                                .ok();
                        })
                        .on_drop(cx.listener(move |panel, dragged, window, cx| {
                            panel.dropped(dragged, drag::Over::Row(id), window, cx)
                        }));
                }
                #[cfg(test)]
                if element.is_drop_target() {
                    drawn_drop.push(row.name.to_string_lossy().into_owned());
                }
                if let Some((position, count)) = place_in_folder(tree, id, &mut places) {
                    element = element.in_set(position, count);
                }
                // An ignored row is left as it is.
                let status = (git && !row.ignored)
                    .then(|| self.git_status(tree, id, row.kind))
                    .flatten();
                if let Some((kind, badge)) = status {
                    let color = vcs_color(kind, cx);
                    element = element
                        .label_color(color)
                        .a11y_description(status_word(kind));
                    element = match badge {
                        Some(letter) => element.badge(letter, color),
                        None => element.dot(color),
                    };
                }
                #[cfg(test)]
                if cut.contains(&id) {
                    drawn_cut.push(row.name.to_string_lossy().into_owned());
                }
                #[cfg(test)]
                drawn.push((row.name.to_string_lossy().into_owned(), {
                    let (label, badge) = element.status();
                    (label, badge.map(|(text, color)| (text.to_string(), color)))
                }));
                element.into_any_element()
            })
            .collect();
        for dir in probes {
            if let Some(probe) = self.markers.request(&dir) {
                self.probe_markers(probe, cx);
            }
        }
        if let Some((at, depth)) = field.filter(|(at, _)| range.contains(at)) {
            let icon = match self.edit.as_ref().map(|edit| edit.kind) {
                // A folder or file with no name yet.
                Some(EditKind::NewFolder) => folder_icon_ref_named("", false),
                _ => file_icon_ref(""),
            };
            rows.insert(at - range.start, self.render_field(depth, icon, cx));
        }
        #[cfg(test)]
        {
            self.drawn_status.extend(drawn);
            self.drawn_folders.extend(drawn_folders);
            self.drawn_cut.extend(drawn_cut);
            self.drawn_selection.extend(drawn_selection);
            self.drawn_drop.extend(drawn_drop);
        }
        if let Some(ix) = seen {
            self.selected_hint = ix;
            #[cfg(test)]
            {
                self.drawn_selected = Some(ix);
            }
        }
        rows
    }

    /// Node `id`'s git status, if it's a changed file or a folder holding
    /// changes (`kind` says which it is), and its badge: the file's status
    /// letter, or none for a folder's dot.
    fn git_status(
        &self,
        tree: &FileTree,
        id: NodeId,
        kind: EntryKind,
    ) -> Option<(ChangeKind, Option<&'static str>)> {
        let path = tree.path(id)?;
        let relative = path.strip_prefix(tree.root_path()).ok()?;
        match kind {
            EntryKind::Dir => Some((*self.git_dirs.get(relative)?, None)),
            EntryKind::File | EntryKind::Symlink => {
                let kind = *self.git_files.get(relative)?;
                Some((kind, Some(git_panel::letter(kind))))
            }
        }
    }

    /// Folder row `id`'s icon, called `name`: by its name, unless its build
    /// files, its parent's or the names above it say more (a module, a
    /// source root). With it, the folders (its own and its parent) whose
    /// build files want a probe: until one lands, the row has what's known.
    fn folder_icon(
        &self,
        tree: &FileTree,
        id: NodeId,
        name: &str,
        expanded: bool,
    ) -> (IconRef, Vec<PathBuf>) {
        let Some(path) = tree.path(id) else {
            return (folder_icon_ref_named(name, expanded), Vec::new());
        };
        let listed = self.listed_markers(tree, id);
        let parent_path = path.parent().unwrap_or(&path);
        let parent = tree.find(parent_path);
        let beside = parent.and_then(|parent| self.listed_markers(tree, parent));
        // The names above it, below the root.
        let relative = path.strip_prefix(tree.root_path()).unwrap_or(&path);
        let mut above = relative.components().rev().skip(1).map(|c| match c {
            Component::Normal(name) => name.to_str(),
            _ => None,
        });
        let context = FolderContext {
            parent: above.next().flatten(),
            grandparent: above.next().flatten(),
            own: build_files(self.markers.markers(&path, listed)),
            beside: build_files(self.markers.markers(parent_path, beside)),
        };
        let icon = folder_icon_ref_in(name, &context, expanded);
        let wanted = [parent_path, &path]
            .into_iter()
            .filter(|dir| self.markers.wants(dir))
            .map(Path::to_owned)
            .collect();
        (icon, wanted)
    }

    /// Folder `id`'s build files from its entries, if it's listed: worked out
    /// once per tree version.
    fn listed_markers(&self, tree: &FileTree, id: NodeId) -> Option<Markers> {
        let mut memo = self.listed_markers.borrow_mut();
        if memo.version != tree.version() {
            memo.version = tree.version();
            memo.dirs.clear();
        }
        *(memo.dirs)
            .entry(id)
            .or_insert_with(|| Markers::of_listing(tree, id))
    }

    /// Runs `probe` in the background, and redraws with what it finds.
    fn probe_markers(&self, probe: MarkerProbe, cx: &mut Context<Self>) {
        let generation = self.generation;
        let probed = cx.background_spawn(async move { probe.run() });
        cx.spawn(async move |this, cx| {
            let probed = probed.await;
            (this.update(cx, |panel, cx| {
                if panel.generation == generation && panel.markers.store(probed) {
                    cx.notify();
                }
            }))
            .ok();
        })
        .detach();
    }

    /// The empty state: what's missing, and the button that starts a
    /// project, `workbench.open_folder`, with its key.
    fn no_folder(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let stack = menu::tree_context(cx);
        let mut button = fe_ui::Button::new(
            verbatim!("project-open-folder"),
            text!("workbench-project-open-folder"),
        )
        .primary()
        .focus_handle(&self.open_folder_focus)
        .debug_selector(|| "project-open-folder".into());
        if let Some(keys) = crate::pane_toolbar::menu_shortcut(new_menu::OPEN_FOLDER, &stack, cx) {
            button = button.shortcut(keys);
        }
        let panel = cx.entity().downgrade();
        let button = button.on_click(move |_, window, cx| {
            (panel.update(cx, |panel, cx| panel.open_folder(window, cx))).ok();
        });
        let _ = window;
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .child(self.message(tr!("workbench-project-no-folder").into(), cx))
            .child(div().px_3().child(button))
            .into_any_element()
    }

    fn message(&self, text: String, cx: &App) -> gpui::AnyElement {
        div()
            .px_3()
            .py_2()
            .text_color(fe_ui::ui_theme(cx).muted_text)
            .child(text)
            .into_any_element()
    }
}

/// Comparing two files or two folders: Select for Compare remembers the
/// primary's entry, one at a time, and Compare with Selected compares it,
/// read-only on the left, with another entry's row of its kind; Compare
/// Selected compares the two selected entries, both files or both folders,
/// the one selected first on the left. Each asks the workbench
/// ([`PanelEvent::Compare`]), which opens two folders' compare. A folder is
/// offered Select for Compare only while the tree shows another folder to
/// pair it with. A remote window's menu offers none of them
/// ([`Self::offer_compare`]).
impl ProjectPanel {
    /// Row `id`'s path from the root, and whether it's a folder's.
    fn compare_rel(&self, id: NodeId) -> Option<(PathBuf, bool)> {
        let tree = self.tree()?;
        let dir = tree.row(id)?.kind == EntryKind::Dir;
        let path = tree.path(id)?;
        Some((path.strip_prefix(tree.root_path()).ok()?.to_owned(), dir))
    }

    /// The entry Select for Compare remembered, by path from the root, and
    /// whether it's a folder, while the tree still has it as that kind.
    fn remembered(&self) -> Option<(&Path, bool)> {
        let (rel, dir) = self.compare.as_ref()?;
        let tree = self.tree()?;
        let id = tree.find(tree.root_path().join(rel))?;
        ((tree.row(id)?.kind == EntryKind::Dir) == *dir).then_some((rel.as_path(), *dir))
    }

    /// Whether the tree shows a folder other than row `id`.
    fn shows_another_folder(&self, id: NodeId) -> bool {
        let Some(tree) = self.tree() else {
            return false;
        };
        (tree.rows(0..tree.row_count())).any(|row| row.id != id && row.kind == EntryKind::Dir)
    }

    /// The path the panel hands out for `rel`, a path from the root.
    fn handed_out(&self, rel: &Path) -> Option<PathBuf> {
        Some(self.root.as_ref()?.join(rel))
    }

    /// Has the menu offer the compare items, or not: the workbench's call,
    /// for a remote window's tree.
    pub(crate) fn offer_compare(&mut self, offered: bool) {
        self.compare_offered = offered;
    }

    /// Whether Select for Compare on row `id` would remember an entry it
    /// doesn't already: a file, or a folder while another is shown.
    pub(super) fn can_select_for_compare(&self, id: Option<NodeId>) -> bool {
        let Some((id, (rel, dir))) = id.and_then(|id| Some((id, self.compare_rel(id)?))) else {
            return false;
        };
        self.compare_offered
            && Some(rel.as_path()) != self.remembered().map(|(rel, _)| rel)
            && (!dir || self.shows_another_folder(id))
    }

    /// Whether Compare with Selected on row `id` would compare: it's an
    /// entry of the remembered one's kind other than it, which is still
    /// there.
    pub(super) fn can_compare_with_selected(&self, id: Option<NodeId>) -> bool {
        let rel = id.and_then(|id| self.compare_rel(id));
        let (Some((rel, dir)), Some((remembered, remembered_dir))) = (rel, self.remembered())
        else {
            return false;
        };
        self.compare_offered && dir == remembered_dir && rel != remembered
    }

    /// The two entries Compare Selected compares, as the panel hands them
    /// out, in the order they were selected: exactly two rows are selected,
    /// both files or both folders.
    fn selected_pair(&self) -> Option<(PathBuf, PathBuf)> {
        let selection = self.selection_in_order();
        let [first, second] = selection[..] else {
            return None;
        };
        let (first, first_dir) = self.compare_rel(first)?;
        let (second, second_dir) = self.compare_rel(second)?;
        (first_dir == second_dir).then_some(())?;
        Some((self.handed_out(&first)?, self.handed_out(&second)?))
    }

    /// Whether Compare Selected would compare.
    pub(super) fn can_compare_selected(&self) -> bool {
        self.compare_offered && self.selected_pair().is_some()
    }

    /// `project_panel.select_for_compare`: remembers the primary's entry,
    /// in place of any before it.
    fn select_for_compare(&mut self) {
        if !self.can_select_for_compare(self.selected) {
            return;
        }
        if let Some(entry) = self.selected.and_then(|id| self.compare_rel(id)) {
            self.compare = Some(entry);
        }
    }

    /// `project_panel.compare_with_selected`: the entry remembered against
    /// the primary's.
    fn compare_with_selected(&mut self, cx: &mut Context<Self>) {
        if !self.can_compare_with_selected(self.selected) {
            return;
        }
        let rel = self.selected.and_then(|id| self.compare_rel(id));
        let left = self.remembered().and_then(|(rel, _)| self.handed_out(rel));
        let right = rel.and_then(|(rel, _)| self.handed_out(&rel));
        if let (Some(left), Some(right)) = (left, right) {
            cx.emit(PanelEvent::Compare { left, right });
        }
    }

    /// `project_panel.compare_selected`: the first selected entry against
    /// the second.
    fn compare_selected(&mut self, cx: &mut Context<Self>) {
        if let Some((left, right)) = self.selected_pair() {
            cx.emit(PanelEvent::Compare { left, right });
        }
    }
}

/// Selecting several rows: see the module's docs.
impl ProjectPanel {
    /// Whether several rows are selected: those of `multi`, which holds the
    /// primary and another.
    fn several(&self) -> bool {
        self.multi.len() > 1 && self.selected.is_some_and(|id| self.multi.contains(&id))
    }

    /// Selects the primary alone, which the selection extends from next.
    fn select_one(&mut self) {
        self.multi.clear();
        self.anchor = self.selected;
        self.picked = self.selected.into_iter().collect();
    }

    /// [`Self::selection`]'s rows in the order they joined it: those
    /// `picked` holds in its order, then any it doesn't in the list's.
    fn selection_in_order(&self) -> Vec<NodeId> {
        let rows: Vec<NodeId> = (self.selection().into_iter()).map(|(_, id)| id).collect();
        let known = (self.picked.iter()).filter(|id| rows.contains(id)).copied();
        let unknown: Vec<NodeId> = (rows.iter())
            .filter(|id| !self.picked.contains(id))
            .copied()
            .collect();
        known.chain(unknown).collect()
    }

    /// Brings `picked` to the selection as it is, however that was made (a
    /// plain click on the active row, a right click): rows no longer
    /// selected go, so one selected again joins at the end. Run before the
    /// selection is extended or toggled.
    fn sync_picked(&mut self) {
        self.picked = self.selection_in_order();
    }

    /// The selected rows the list shows, in its order, as their tree
    /// indices and nodes: the primary alone unless several are selected.
    /// What acts on the selection acts on these.
    pub(super) fn selection(&self) -> Vec<(usize, NodeId)> {
        if !self.several() {
            return (self.selected_index().zip(self.selected).into_iter()).collect();
        }
        let Some(tree) = self.tree() else {
            return Vec::new();
        };
        (self.list_rows(0..self.list_count()).into_iter())
            .filter_map(|ix| {
                let id = tree.rows(ix..ix + 1).next()?.id;
                self.multi.contains(&id).then_some((ix, id))
            })
            .collect()
    }

    /// The row selections extend from, if the list shows it: the anchor
    /// while several rows are selected, else the primary.
    fn anchor_index(&self) -> Option<usize> {
        let tree = self.tree()?;
        let anchor = if self.several() {
            self.anchor
        } else {
            self.selected
        };
        let ix = Self::index_of(tree, anchor, 0)?;
        self.shows(ix).then_some(ix)
    }

    /// Shift-click on tree row `ix`, and shift-up and shift-down: selects
    /// the rows the list shows from the anchor to it, it the primary. With
    /// no row selected it's selected alone.
    fn extend_to(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.sync_picked();
        let Some(from) = self.anchor_index() else {
            self.select_row(ix, cx);
            return self.selected_count_changed(cx);
        };
        let Some(tree) = self.tree() else {
            return;
        };
        let anchor = tree.rows(from..from + 1).next().map(|row| row.id);
        let (low, high) = (from.min(ix), from.max(ix));
        let mut range: Vec<usize> = (self.list_rows(0..self.list_count()).into_iter())
            .filter(|row| (low..=high).contains(row))
            .collect();
        // The rows join in the order the range reaches them: outwards from
        // the anchor.
        range.sort_by_key(|row| row.abs_diff(from));
        let range: Vec<NodeId> = (range.into_iter())
            .filter_map(|row| Some(tree.rows(row..row + 1).next()?.id))
            .collect();
        let multi: HashSet<NodeId> = range.iter().copied().collect();
        let mut picked = self.picked.clone();
        if !self.make_primary(ix, cx) {
            return;
        }
        picked.retain(|id| multi.contains(id));
        let joined: Vec<NodeId> = (range.into_iter())
            .filter(|id| !picked.contains(id))
            .collect();
        picked.extend(joined);
        self.picked = picked;
        self.multi = multi;
        self.anchor = anchor;
        self.selected_count_changed(cx);
    }

    /// Cmd-click (ctrl-click off macOS) on tree row `ix`: selects it too,
    /// the primary and the anchor, or, if it's selected, no longer, the
    /// primary moving to the nearest still selected below it, or else
    /// above, or with none left none selected.
    fn toggle_selected(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(id) = self
            .tree()
            .and_then(|tree| tree.rows(ix..ix + 1).next().map(|row| row.id))
        else {
            return;
        };
        self.sync_picked();
        let mut multi: HashSet<NodeId> = (self.selection().into_iter()).map(|(_, id)| id).collect();
        if multi.is_empty() {
            self.select_row(ix, cx);
            return self.selected_count_changed(cx);
        }
        if !multi.remove(&id) {
            multi.insert(id);
            self.picked.retain(|picked| *picked != id);
            self.make_primary(ix, cx);
            self.multi = multi;
            self.anchor = Some(id);
            return self.selected_count_changed(cx);
        }
        self.picked.retain(|picked| *picked != id);
        if multi.is_empty() {
            self.selected = None;
            self.select_one();
            cx.notify();
            return self.selected_count_changed(cx);
        }
        if self.selected == Some(id) {
            let left = self.selection();
            let left = left.iter().filter(|(_, row)| multi.contains(row));
            let below = left.clone().find(|(row, _)| *row > ix);
            let Some(&(primary, _)) = below.or(left.clone().next_back()) else {
                return;
            };
            self.make_primary(primary, cx);
        }
        self.multi = multi;
        self.anchor = self.selected;
        if self.multi.len() == 1 {
            self.select_one();
        }
        cx.notify();
        self.selected_count_changed(cx);
    }

    /// Shift-up and shift-down, `delta` -1 or 1: extends the selection from
    /// the anchor to the row the list shows above or below the primary.
    /// With no row selected, it moves the selection as up and down do.
    fn extend_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(at) = self.selected_index() else {
            self.move_selection(delta, cx);
            if self.selected_index().is_some() {
                self.selected_count_changed(cx);
            }
            return;
        };
        let rows = self.list_rows(0..self.list_count());
        let Ok(pos) = rows.binary_search(&at) else {
            return;
        };
        let Some(&next) = pos.checked_add_signed(delta).and_then(|pos| rows.get(pos)) else {
            return;
        };
        self.extend_to(next, cx);
    }

    /// Shift-up and shift-down, which no binding names: they extend the
    /// selection ([`Self::extend_by`]), unless the name field or the
    /// filter's box has the keys, or the right-click menu is open.
    fn on_extend_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let only_shift = modifiers.shift
            && !(modifiers.control || modifiers.alt || modifiers.platform || modifiers.function);
        let delta = match keystroke.key.as_str() {
            "up" if only_shift => -1,
            "down" if only_shift => 1,
            _ => return,
        };
        if self.menu_open() || self.field_focused(window, cx) || self.filter_focused(window, cx) {
            return;
        }
        self.cancel_reveal();
        self.extend_by(delta, cx);
        cx.stop_propagation();
    }

    /// Whether a menu is open, the right-click one or the New menu: the
    /// panel's keys are then the menu's.
    fn menu_open(&self) -> bool {
        self.menu.is_some() || self.new_menu.is_some()
    }

    /// Shows Restricted Mode's shield on the root's row for `restricted`,
    /// none for `None`: the root's row is then drawn as ever.
    pub(crate) fn set_restricted(
        &mut self,
        restricted: Option<Restricted>,
        cx: &mut Context<Self>,
    ) {
        if self.restricted != restricted {
            self.restricted = restricted;
            cx.notify();
        }
    }

    /// Says how many rows are selected to a screen reader, as the
    /// selection grows or shrinks by a click or a key.
    fn selected_count_changed(&mut self, cx: &mut Context<Self>) {
        let count = self.selection().len();
        let said = tr!("workbench-project-selected-count", count = count);
        #[cfg(test)]
        {
            self.announced = Some(said.to_string());
        }
        fe_ui::announce(cx, said, fe_ui::Politeness::Polite);
    }
}

/// The root row's Restricted Mode shield for `root`: the 14 px
/// shield-alert glyph in `restricted.icon`, a button named Restricted Mode
/// with what that means as its tooltip and description, which runs
/// `workbench.manage_trust`. A press leaves the focus where it is.
fn restricted_shield(root: &Restricted, window: &mut Window, cx: &mut App) -> gpui::AnyElement {
    let label = Restricted::label();
    let detail = root.detail();
    let color = cx.theme().colors.restricted.icon;
    let tooltip = detail.clone();
    let shield = div()
        .id(RESTRICTED_ID)
        .debug_selector(|| RESTRICTED_ID.into())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .ml_1()
        .size(RESTRICTED_GLYPH + px(4.))
        .rounded(px(3.))
        .cursor_pointer()
        .hover(|style| style.bg(cx.theme().colors.list.row_hover))
        .child(
            gpui::svg()
                .path(Icon::ShieldAlert.path())
                .size(RESTRICTED_GLYPH)
                .flex_none()
                .text_color(color),
        )
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(|_, window, cx| {
            let manage = fe_command::Invocation::of(MANAGE_TRUST).expect("a valid command ID");
            let dispatched =
                kiln::platform::command_actions::dispatch_invocation(manage, window, cx);
            if let Err(error) = dispatched {
                log::warn!("{error}");
            }
        })
        .tooltip(fe_ui::tooltip_text(tooltip));
    let states = fe_ui::States {
        description: Some(detail),
        ..fe_ui::States::default()
    };
    fe_ui::node_with(shield, window, cx, Role::Button, label, states).into_any_element()
}

impl Render for ProjectPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.column_drawn = self.git_repo;
        if self.git_held.is_some() && self.git_held_queued != Some(self.reservation) {
            let reservation = self.reservation;
            self.git_held_queued = Some(reservation);
            // Run once this frame's drawn: the foreground runs it after
            // the render that reserved the column, never within it.
            cx.spawn(async move |this, cx| {
                this.update(cx, |panel, cx| panel.show_held_statuses(reservation, cx))
                    .ok();
            })
            .detach();
        }
        self.draw_pending_new_menu(window, cx);
        #[cfg(test)]
        {
            self.built.clear();
            self.drawn_selected = None;
            self.drawn_selection.clear();
            self.drawn_status.clear();
            self.drawn_cut.clear();
            self.drawn_drop.clear();
            self.drawn_folders.clear();
        }
        // A drag dropped elsewhere, or stopped.
        self.end_drag(cx);
        // Something selected a row of its own (the right-click menu, say):
        // the rows selected with the one before go.
        if !self.several() && !self.multi.is_empty() {
            self.multi.clear();
        }
        // The root's row: the folder's name, as it's spelled.
        let root = match &self.state {
            State::Open(tree) => tree.root_path().file_name(),
            _ => self.root.as_deref().and_then(Path::file_name),
        }
        .map(|name| name.to_string_lossy().into_owned());
        // A drop in the root tints its row and the list.
        let root_drop = (self.drop_target())
            .is_some_and(|dir| self.tree().is_some_and(|tree| tree.root() == dir));
        let root_tint = root_drop.then(|| TreeRow::drop_color(cx));
        #[cfg(test)]
        {
            self.drawn_root = root.clone();
            self.drawn_root_drop = root_drop;
        }
        let shield = (self.root.is_some())
            .then(|| {
                self.restricted
                    .as_ref()
                    .map(|root| restricted_shield(root, window, cx))
            })
            .flatten();
        #[cfg(test)]
        {
            self.drawn_restricted =
                (shield.as_ref()).map(|_| (Restricted::label().into(), self.restricted_detail()));
        }
        let root = root.map(|name| {
            div()
                .debug_selector(|| "project-root".into())
                .when_some(root_tint, |root, tint| root.bg(tint))
                .flex_none()
                .h(ROW_HEIGHT)
                .flex()
                .items_center()
                .pl(ROOT_INSET)
                .pr_2()
                .font_weight(FontWeight::MEDIUM)
                .child(div().min_w_0().truncate().child(name))
                .children(shield)
        });
        let field = self.list_field().is_some();
        // How many rows the list holds, if it's drawn.
        let mut listed = None;
        let body = match &self.state {
            State::NoFolder => self.no_folder(window, cx),
            State::Opening => div().into_any_element(),
            State::Failed(message) => self.message(message.resolve().into(), cx),
            State::Open(_) => {
                let rows = if self.filtered().is_some_and(|view| view.is_empty()) && !field {
                    self.message(filter::no_matches().into(), cx)
                } else {
                    let count = self.list_count() + usize::from(field);
                    listed = Some(count);
                    uniform_list(
                        "project-rows",
                        count,
                        cx.processor(|panel, range, window, cx| {
                            panel.render_rows(range, window, cx)
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .into_any_element()
                };
                // The tree's empty space, below its rows or the line saying
                // none match: a row's own right click takes its press.
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .when_some(root_tint, |body, tint| body.bg(tint))
                    .child(rows)
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|panel, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            panel.open_menu(None, event.position, window, cx);
                        }),
                    )
                    .into_any_element()
            }
        };
        let filter = self.render_filter(cx);
        // Vim's tree keys are off while the name field or the filter's box
        // takes typing.
        let typing = self.edit.is_some() || self.filter_typing();
        let context = if self.menu_open() {
            menu::MENU_KEY_CONTEXT
        } else if self.dragging() {
            drag::DRAG_KEY_CONTEXT
        } else if fe_gpui::vim_enabled(cx) && !typing {
            VIM_KEY_CONTEXT
        } else {
            KEY_CONTEXT
        };
        let theme = fe_ui::ui_theme(cx);
        let panel = div()
            .id("project-tree")
            .track_focus(&self.focus)
            .key_context(context)
            .on_action(cx.listener(Self::on_run_command))
            .on_key_down(cx.listener(Self::on_menu_key))
            .on_key_down(cx.listener(Self::on_new_menu_key))
            .on_key_down(cx.listener(Self::on_extend_key))
            .on_key_down(cx.listener(Self::on_drag_key))
            // Rows dragged over the panel, and dropped where no row takes
            // them: in the root.
            .on_drag_move(cx.listener(Self::drag_moved))
            .on_drop(cx.listener(|panel, dragged, window, cx| {
                panel.dropped(dragged, drag::Over::Root, window, cx)
            }))
            .debug_selector(|| "sidebar-panel".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme.border)
            .bg(theme.panel_background)
            .text_color(theme.text)
            .text_size(UI_BODY.size)
            .line_height(UI_BODY.line_height)
            .children(root)
            .children(filter)
            .child(body)
            .children(
                (self.status.as_ref()).map(|status| self.message(status.resolve().into(), cx)),
            )
            .children(self.render_menu(window, cx))
            .children(self.render_new_menu(window, cx))
            .child(self.drag_layout_probe(listed, cx));
        // To a screen reader the panel is the `Tree` "Files", its rows the
        // tree's items (the list holds no node of its own). It's what takes
        // focus, so the selected row can be its active descendant.
        fe_ui::node(panel, window, cx, Role::Tree, tr!("workbench-project-tree"))
    }
}

impl Focusable for ProjectPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Whether new trees list ignored entries: unless `tree.show_ignored` is
/// off in the app's settings. Tests with no settings global list them only
/// if they ask.
pub(crate) fn show_ignored(cx: &App) -> bool {
    let settings = cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>();
    #[cfg(test)]
    let default = tests::SHOW_IGNORED.get();
    #[cfg(not(test))]
    let default = true;
    settings.map_or(default, |global| global.settings().tree.show_ignored)
}

/// Which status a folder holding several shows: the highest.
fn precedence(kind: ChangeKind) -> u8 {
    match kind {
        ChangeKind::Untracked => 0,
        ChangeKind::Added => 1,
        ChangeKind::Deleted => 2,
        ChangeKind::Modified => 3,
        ChangeKind::Conflicted => 4,
    }
}

/// What a panel command asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelOp {
    SelectPrev,
    SelectNext,
    CollapseOrParent,
    ExpandOrFirstChild,
    Open,
    OpenToSide,
    SelectFirst,
    SelectLast,
    NewFile,
    NewFolder,
    Rename,
    Delete,
    Duplicate,
    CopyPath,
    CopyRelativePath,
    RevealInOs,
    OpenInTerminal,
    FindInFolder,
    Toggle,
    ExpandAll,
    CollapseAll,
    ToggleIgnored,
    Refresh,
    Cut,
    Copy,
    Paste,
    Filter,
    ClearFilter,
    Undo,
    Redo,
    SelectForCompare,
    CompareWithSelected,
    CompareSelected,
}

/// The [`CommandTarget`] of panel commands: the op to do.
pub(crate) struct PanelCommands;

impl CommandTarget for PanelCommands {
    type Tx = ();
    type Target<'a> = Option<PanelOp>;
}

struct Commands(Rc<Registry<PanelCommands>>);

impl Global for Commands {}

/// Registers the panel's commands, and the keys of its name field
/// ([`fe_ui::TextField`]) in that field's own key context.
pub(crate) fn init(cx: &mut App) {
    cx.set_global(Commands(Rc::new(registry())));
    // The name field's caret, selection and clipboard keys.
    cx.bind_keys(fe_ui::TextField::key_bindings(cfg!(target_os = "macos")));
}

/// The title command `id` registers with: its `command-<id>` message,
/// which `label()` resolves again in the active locale wherever it's shown.
fn command_title(id: &str) -> gpui::SharedString {
    kiln_l10n::message(&fe_command::l10n::command_key(id))
}

pub(crate) fn registry() -> Registry<PanelCommands> {
    use PanelOp::*;
    let commands = [
        ("project_panel.select_prev", KEY_CONTEXT, SelectPrev),
        ("project_panel.select_next", KEY_CONTEXT, SelectNext),
        (
            "project_panel.collapse_or_parent",
            KEY_CONTEXT,
            CollapseOrParent,
        ),
        (
            "project_panel.expand_or_first_child",
            KEY_CONTEXT,
            ExpandOrFirstChild,
        ),
        ("project_panel.open", KEY_CONTEXT, Open),
        ("project_panel.open_to_side", KEY_CONTEXT, OpenToSide),
        ("project_panel.select_first", KEY_CONTEXT, SelectFirst),
        ("project_panel.select_last", KEY_CONTEXT, SelectLast),
        ("project_panel.new_file", KEY_CONTEXT, NewFile),
        ("project_panel.new_folder", KEY_CONTEXT, NewFolder),
        ("project_panel.rename", KEY_CONTEXT, Rename),
        ("project_panel.delete", KEY_CONTEXT, Delete),
        ("project_panel.duplicate", KEY_CONTEXT, Duplicate),
        ("project_panel.copy_path", KEY_CONTEXT, CopyPath),
        (
            "project_panel.copy_relative_path",
            KEY_CONTEXT,
            CopyRelativePath,
        ),
        ("project_panel.reveal_in_os", KEY_CONTEXT, RevealInOs),
        (
            "project_panel.open_in_terminal",
            KEY_CONTEXT,
            OpenInTerminal,
        ),
        ("project_panel.find_in_folder", KEY_CONTEXT, FindInFolder),
        ("project_panel.toggle", KEY_CONTEXT, Toggle),
        ("project_panel.expand_all", KEY_CONTEXT, ExpandAll),
        ("project_panel.collapse_all", KEY_CONTEXT, CollapseAll),
        ("project_panel.toggle_ignored", KEY_CONTEXT, ToggleIgnored),
        ("project_panel.refresh", KEY_CONTEXT, Refresh),
        ("project_panel.cut", KEY_CONTEXT, Cut),
        ("project_panel.copy", KEY_CONTEXT, Copy),
        ("project_panel.paste", KEY_CONTEXT, Paste),
        ("project_panel.filter", KEY_CONTEXT, Filter),
        ("project_panel.clear_filter", KEY_CONTEXT, ClearFilter),
        ("project_panel.undo", KEY_CONTEXT, Undo),
        ("project_panel.redo", KEY_CONTEXT, Redo),
        (
            "project_panel.select_for_compare",
            KEY_CONTEXT,
            SelectForCompare,
        ),
        (
            "project_panel.compare_with_selected",
            KEY_CONTEXT,
            CompareWithSelected,
        ),
        (
            "project_panel.compare_selected",
            KEY_CONTEXT,
            CompareSelected,
        ),
    ];
    let mut registry = Registry::new();
    // Undo and redo only where what goes to the Trash can be put back.
    let commands =
        (commands.into_iter()).filter(|(_, _, op)| undo::supported() || !matches!(op, Undo | Redo));
    for (id, context, op) in commands {
        registry
            .register(
                id,
                &command_title(id),
                move |target: &mut Option<PanelOp>, _: &Actor| {
                    *target = Some(op);
                    Ok(Dispatched::new(Effect::Notify))
                },
            )
            .expect("project panel command IDs are valid and distinct")
            .context(ContextPredicate::identifier(context));
    }
    // The workbench's typed command, which knows the active file: listed
    // still, it names no op, so the panel passes it on.
    registry
        .register(
            REVEAL_ACTIVE,
            &command_title(REVEAL_ACTIVE),
            |_: &mut Option<PanelOp>, _: &Actor| Ok(Dispatched::new(Effect::Notify)),
        )
        .expect("project panel command IDs are valid and distinct")
        .context(ContextPredicate::identifier(crate::KEY_CONTEXT));
    registry
}

/// The op of `run`, if it's a panel command that applies in its context.
pub(crate) fn op(run: &RunCommand, cx: &App) -> Option<PanelOp> {
    let registry = cx.try_global::<Commands>()?.0.clone();
    registry.get(&run.0.command)?;
    let mut op = None;
    if let Err(error) = registry.dispatch(&mut op, &run.0) {
        log::warn!("{error}");
    }
    op
}

#[cfg(test)]
impl ProjectPanel {
    /// The row the last frame drew selected.
    pub(crate) fn drawn_selected(&self) -> Option<usize> {
        self.drawn_selected
    }

    /// The selected row's index, if it's shown.
    pub(crate) fn selected_row(&self) -> Option<usize> {
        self.selected_index()
    }

    /// Every selected row the list shows, by index, in order.
    pub(crate) fn selected_rows(&self) -> Vec<usize> {
        self.selection().into_iter().map(|(ix, _)| ix).collect()
    }

    /// Every row the last frame drew selected, the primary's included,
    /// each once.
    pub(crate) fn drawn_selection(&self) -> Vec<usize> {
        let mut drawn = self.drawn_selection.clone();
        drawn.sort_unstable();
        drawn.dedup();
        drawn
    }

    /// What the panel last said to a screen reader of the selection.
    pub(crate) fn announced(&self) -> Option<String> {
        self.announced.clone()
    }

    /// The row ranges the last frame built.
    pub(crate) fn built(&self) -> Vec<Range<usize>> {
        self.built.clone()
    }

    /// Whether `dir`'s failed listing waits for a change to be retried.
    pub(crate) fn waits_to_retry(&self, dir: NodeId) -> bool {
        self.failed.get(&dir) == Some(&self.epoch)
    }

    /// Where the list was laid out in the last frame.
    pub(crate) fn list_bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        self.scroll.0.borrow().base_handle.bounds()
    }

    /// Where row `ix` was laid out in the last frame, from the list's bounds,
    /// scroll offset and measured row height.
    pub(crate) fn row_bounds(&self, ix: usize) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.tree()?;
        let count = self.list_count() + usize::from(self.field_row().is_some());
        let ix = self.list_pos(ix);
        let state = self.scroll.0.borrow();
        let list = state.base_handle.bounds();
        let height = state.last_item_size?.contents.height / count as f32;
        let top = list.origin.y + state.base_handle.offset().y + height * ix as f32;
        Some(gpui::Bounds::new(
            gpui::point(list.origin.x, top),
            gpui::size(list.size.width, height),
        ))
    }
}

/// How often the project tree asks again whether its root is in a git
/// repository while no statuses show ([`ProjectPanel::poll_repository`]):
/// a few `stat`s up the root's ancestors.
const REPOSITORY_POLL: Duration = Duration::from_secs(2);

/// Whether `root` is in a git working tree, as git's discovery finds one,
/// through `fs`, the window's host's: from `root` up, the first `.git`
/// that's a file decides, a valid `gitdir:` file naming a git directory
/// being a repository and any other file none (git stops there with an
/// error); a `.git` folder that's a git directory is a repository, and
/// any other, empty or not git's, is passed over for the folder above.
/// The folders above are those of `root` resolved, symlinks followed, as
/// git walks up from the working directory's real path.
fn in_git_repository(root: &Path, fs: &dyn fe_host::FsHost) -> bool {
    let root = fs.canonicalize(root).unwrap_or_else(|_| root.to_owned());
    for dir in root.ancestors() {
        let marker = dir.join(".git");
        match fs.stat(&marker) {
            Ok(Some(stat)) if stat.kind == FileKind::File => {
                return (small_text(&marker, fs).as_deref())
                    .and_then(|text| text.strip_prefix("gitdir:"))
                    .map(str::trim)
                    .is_some_and(|to| !to.is_empty() && is_git_dir(&dir.join(to), fs));
            }
            Ok(Some(stat)) if stat.kind == FileKind::Dir && is_git_dir(&marker, fs) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Whether `dir` is a git directory, as git's own check has it: a valid
/// `HEAD` ([`good_head`]), and `objects` and `refs` folders in it or, for a linked worktree's, in
/// the common directory its `commondir` file names.
fn is_git_dir(dir: &Path, fs: &dyn fe_host::FsHost) -> bool {
    let is = |path: &Path, kind| matches!(fs.stat(path), Ok(Some(stat)) if stat.kind == kind);
    if !good_head(dir, fs) {
        return false;
    }
    let common = (small_text(&dir.join("commondir"), fs))
        .map(|text| dir.join(text.trim_end()))
        .unwrap_or_else(|| dir.to_owned());
    is(&common.join("objects"), FileKind::Dir) && is(&common.join("refs"), FileKind::Dir)
}

/// Whether `dir`'s `HEAD` is one git takes. A symlink is by its target
/// alone, which must start `refs/`, whether or not that ref exists. Any
/// other file is by its text ([`valid_head`]). A host that can't read a
/// link's target takes a symlink by the text it leads to, or as an
/// unborn branch's if it leads nowhere ([`unborn_symlink_head`]).
fn good_head(dir: &Path, fs: &dyn fe_host::FsHost) -> bool {
    let head = dir.join("HEAD");
    if let Ok(target) = fs.read_link(&head) {
        let target = target.as_os_str().as_encoded_bytes();
        return target.starts_with(b"refs/") || cfg!(windows) && target.starts_with(b"refs\\");
    }
    small_text(&head, fs).is_some_and(|head| valid_head(&head)) || unborn_symlink_head(dir, fs)
}

/// Whether `dir`'s `HEAD` is a symlink naming nothing, as git's
/// symlink form (`core.preferSymlinkRefs`) is on an unborn branch, its
/// `refs/heads/…` not made yet. A symlink naming a ref that exists reads
/// as the ref's object id, which [`valid_head`] takes. For a host that
/// can't read a link's target: git's check that it's under `refs/` is
/// left out.
fn unborn_symlink_head(dir: &Path, fs: &dyn fe_host::FsHost) -> bool {
    matches!(fs.stat(&dir.join("HEAD")), Ok(None))
        && (fs.list_dir(dir).ok().into_iter().flatten())
            .any(|entry| entry.name == "HEAD" && entry.kind == FileKind::Symlink)
}

/// Whether `head`, a `HEAD` file's text, is one git takes (its
/// `validate_headref`): `ref:` then a name under `refs/`, or a detached
/// head's object id, 40 or 64 hex digits.
fn valid_head(head: &str) -> bool {
    if let Some(name) = head.strip_prefix("ref:") {
        return name.trim_start().starts_with("refs/");
    }
    let hex = head.bytes().take_while(u8::is_ascii_hexdigit).count();
    matches!(hex, 40 | 64) && head[hex..].trim().is_empty()
}

/// The text of the file at `path` if it's a few lines of UTF-8, as git's
/// pointer files are; `None` for anything else, or nothing there.
fn small_text(path: &Path, fs: &dyn fe_host::FsHost) -> Option<String> {
    const MAX: u64 = 4096;
    let stat = fs.stat(path).ok()??;
    if stat.kind != FileKind::File || stat.stamp.len > MAX {
        return None;
    }
    let (bytes, _) = fs.read(path).ok()?;
    String::from_utf8(bytes).ok()
}

/// What a row was built with: its label's colour, if it set one, and its
/// badge and the badge's colour, if any.
#[cfg(test)]
pub(crate) type DrawnStatus = (Option<gpui::Hsla>, Option<(String, gpui::Hsla)>);

#[cfg(test)]
impl ProjectPanel {
    /// Each row the last frame built, by name, and the status it drew.
    pub(crate) fn drawn_status(&self) -> Vec<(String, DrawnStatus)> {
        self.drawn_status.clone()
    }

    /// Each folder row the last frame built, by name, and its icon.
    pub(crate) fn drawn_folders(&self) -> Vec<(String, IconRef)> {
        self.drawn_folders.clone()
    }

    /// Each row the last frame drew dimmed as cut, by name.
    pub(crate) fn drawn_cut(&self) -> Vec<String> {
        self.drawn_cut.clone()
    }

    /// The root row's text the last frame drew, if it drew one.
    pub(crate) fn drawn_root(&self) -> Option<String> {
        self.drawn_root.clone()
    }

    /// The Restricted Mode shield's name and tooltip the last frame drew,
    /// if it drew it.
    pub(crate) fn drawn_restricted(&self) -> Option<(String, String)> {
        self.drawn_restricted.clone()
    }

    fn restricted_detail(&self) -> String {
        (self.restricted.as_ref()).map_or_else(String::new, |root| root.detail().into())
    }

    /// Each row the last frame drew tinted as where a drop would go, by
    /// name, and whether it tinted the root's row and the list so.
    /// Each once: the list measures its first row as well as building it.
    pub(crate) fn drawn_drop(&self) -> (Vec<String>, bool) {
        let mut drawn: Vec<String> = Vec::new();
        for name in &self.drawn_drop {
            if !drawn.contains(name) {
                drawn.push(name.clone());
            }
        }
        (drawn, self.drawn_root_drop)
    }
}

#[path = "project_panel_ops.rs"]
mod ops;

pub(crate) use ops::running;

#[path = "project_panel_nav.rs"]
mod nav;

#[cfg(test)]
#[path = "project_panel_nav_tests.rs"]
mod nav_tests;

#[path = "project_panel_clipboard.rs"]
mod clipboard;

#[cfg(test)]
#[path = "project_panel_clipboard_tests.rs"]
mod project_panel_clipboard_tests;

#[path = "project_panel_filter.rs"]
mod filter;

#[path = "project_panel_menu.rs"]
mod menu;

#[path = "project_panel_new_menu.rs"]
pub(crate) mod new_menu;

#[path = "project_new_templates.rs"]
pub(crate) mod templates;

#[path = "project_panel_drag.rs"]
mod drag;

#[path = "project_panel_os.rs"]
mod os;
#[path = "project_panel_undo.rs"]
mod undo;

#[cfg(test)]
#[path = "project_panel_filter_tests.rs"]
mod project_panel_filter_tests;

#[cfg(test)]
#[path = "project_panel_hover_tests.rs"]
mod hover_tests;

#[cfg(test)]
#[path = "project_panel_git_status_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "project_ignored_tests.rs"]
mod ignored_tests;

// Unix: one case is a symlink HEAD.
#[cfg(all(test, unix))]
mod repository_tests {
    use std::{
        fs, io,
        path::{Path, PathBuf},
        process::Command,
    };

    use fe_gpui::{EditorSettings, EditorTheme};
    use fe_host::{DirEntry, DiskStamp, FsHost, LocalFs, Stat, WriteError, WriteExpect};
    use gpui::TestAppContext;

    use super::in_git_repository;
    use crate::{Launch, Workbench};

    /// Runs `git` in `dir`, with the developer's own config shut out:
    /// whether it succeeded, and what it printed.
    fn git(dir: &Path, args: &[&str]) -> (bool, String) {
        let output = Command::new("git")
            .args([
                "-c",
                "init.defaultBranch=main",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("git runs");
        let out = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (output.status.success(), out)
    }

    /// A `.git` folder with `head` for its HEAD and `objects` and `refs`.
    fn fake_git_dir(dir: &Path, head: &str) {
        let marker = dir.join(".git");
        fs::create_dir_all(marker.join("objects")).unwrap();
        fs::create_dir_all(marker.join("refs")).unwrap();
        fs::write(marker.join("HEAD"), head).unwrap();
    }

    /// Each folder is found in a repository just where git says it's in a
    /// work tree: invalid `.git` files, `.git` folders that aren't git's
    /// (empty, or with an invalid HEAD) inside and outside a repository, a
    /// detached HEAD, a linked worktree, a `gitdir:` file and an unborn
    /// branch's HEAD symlink.
    #[test]
    fn a_root_is_in_a_repository_just_where_git_finds_one() {
        let dir = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(dir.path()).unwrap();
        let (parent, lone) = (base.join("parent"), base.join("lone"));
        for folder in [
            "parent/junk_file",
            "parent/empty_dir/.git",
            "parent/bad_head",
            "lone/junk_file",
            "lone/empty_dir/.git",
            "lone/bad_head",
            "lone/ref_outside_refs",
            "lone/detached",
            "lone/gitdir_file",
            "lone/plain",
            "lone/unborn_symlink",
            "parent/sub",
        ] {
            fs::create_dir_all(base.join(folder)).unwrap();
        }
        // Symlinked roots: one outside to a folder in the repository, one
        // in the repository to a folder outside.
        std::os::unix::fs::symlink(parent.join("sub"), base.join("link_in")).unwrap();
        std::os::unix::fs::symlink(lone.join("plain"), parent.join("link_out")).unwrap();
        assert!(git(&parent, &["init", "-q"]).0);
        assert!(git(&parent, &["commit", "-q", "--allow-empty", "-m", "first"]).0);
        assert!(git(&parent, &["worktree", "add", "-q", "../worktree"]).0);
        for junk in [parent.join("junk_file"), lone.join("junk_file")] {
            fs::write(junk.join(".git"), "not a repository\n").unwrap();
        }
        fake_git_dir(&parent.join("bad_head"), "junk\n");
        fake_git_dir(&lone.join("bad_head"), "junk\n");
        fake_git_dir(&lone.join("ref_outside_refs"), "ref: heads/main\n");
        fake_git_dir(&lone.join("detached"), &format!("{}\n", "a1".repeat(20)));
        let gitdir = format!("gitdir: {}\n", parent.join(".git").display());
        fs::write(lone.join("gitdir_file/.git"), gitdir).unwrap();
        // HEAD as a symlink to an unborn branch's ref, which isn't made.
        let unborn = lone.join("unborn_symlink");
        assert!(git(&unborn, &["init", "-q"]).0);
        link_head(&unborn, "refs/heads/main");
        for (folder, target, _) in HEAD_LINKS {
            let folder = lone.join(folder);
            fs::create_dir_all(&folder).unwrap();
            assert!(git(&folder, &["init", "-q"]).0);
            assert!(git(&folder, &["commit", "-q", "--allow-empty", "-m", "first"]).0);
            // What the links outside `refs/` lead to, a valid HEAD.
            fs::write(folder.join(".git/real_head"), "ref: refs/heads/main\n").unwrap();
            link_head(&folder, target);
        }

        let host = LocalFs;
        let roots = [
            "parent",
            "parent/junk_file",
            "parent/empty_dir",
            "parent/bad_head",
            "worktree",
            "lone/junk_file",
            "lone/empty_dir",
            "lone/bad_head",
            "lone/ref_outside_refs",
            "lone/detached",
            "lone/gitdir_file",
            "lone/plain",
            "lone/unborn_symlink",
            "link_in",
            "parent/link_out",
        ];
        let mut found = Vec::new();
        let mut gits = Vec::new();
        for root in roots {
            let path = base.join(root);
            found.push((root, in_git_repository(&path, &host)));
            gits.push((root, git_finds_one(&path)));
        }
        assert_eq!(found, gits);
        // The cases are what they say.
        let expected = [
            true, false, true, true, true, false, false, false, false, true, true, false, true,
            true, false,
        ];
        assert_eq!(
            found.iter().map(|(_, repo)| *repo).collect::<Vec<_>>(),
            expected
        );
        for (folder, target, taken) in HEAD_LINKS {
            let path = lone.join(folder);
            assert_eq!(git_finds_one(&path), taken, "git: HEAD -> {target}");
            assert_eq!(in_git_repository(&path, &host), taken, "HEAD -> {target}");
        }
    }

    /// Repositories whose `HEAD` is a symlink: the folder, the link's
    /// target, and whether git takes it.
    const HEAD_LINKS: [(&str, &str, bool); 6] = [
        ("link_to_ref", "refs/heads/main", true),
        ("link_to_missing_ref", "refs/heads/none", true),
        ("link_to_file", "real_head", false),
        ("link_around", "../.git/refs/heads/main", false),
        ("link_dangling", "heads/main", false),
        ("link_to_refs", "refs", false),
    ];

    /// Makes the `HEAD` of `dir`'s repository a symlink to `target`.
    fn link_head(dir: &Path, target: &str) {
        fs::remove_file(dir.join(".git/HEAD")).unwrap();
        std::os::unix::fs::symlink(target, dir.join(".git/HEAD")).unwrap();
    }

    fn git_finds_one(dir: &Path) -> bool {
        let (ok, out) = git(dir, &["rev-parse", "--is-inside-work-tree"]);
        ok && out == "true"
    }

    /// [`fe_host::LocalFs`] as a host that can't read a link's target.
    struct NoReadLink;

    impl FsHost for NoReadLink {
        fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
            LocalFs.read(path)
        }

        fn write_atomic(
            &self,
            path: &Path,
            bytes: &[u8],
            expect: WriteExpect,
        ) -> Result<DiskStamp, WriteError> {
            LocalFs.write_atomic(path, bytes, expect)
        }

        fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
            LocalFs.stat(path)
        }

        fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
            LocalFs.list_dir(path)
        }

        fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
            LocalFs.canonicalize(path)
        }
    }

    /// Without `read_link`, which fails as `Unsupported`, a symlink `HEAD`
    /// leading nowhere is taken whatever its target, and one leading to a
    /// valid `HEAD` by that text.
    #[test]
    fn a_host_without_read_link_takes_a_head_symlink_by_where_it_leads() {
        let dir = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(dir.path()).unwrap();
        for (folder, target) in [("dangling", "heads/main"), ("to_file", "real_head")] {
            let folder = base.join(folder);
            fake_git_dir(&folder, "junk\n");
            fs::write(folder.join(".git/real_head"), "ref: refs/heads/main\n").unwrap();
            link_head(&folder, target);
            let error = NoReadLink.read_link(&folder.join(".git/HEAD")).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
            assert!(in_git_repository(&folder, &NoReadLink), "{target}");
            assert!(!in_git_repository(&folder, &LocalFs), "{target}");
        }
    }

    /// The answer that comes with the tree stands while a newer ask, such
    /// as the recheck empty statuses start as the tree opens, is still
    /// out, so the tree's first frame has it; the newer answer then
    /// replaces it, and an older one landing after a newer is dropped.
    #[gpui::test]
    fn an_answer_stands_till_a_newer_one_lands(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            fe_gpui::init(cx);
            crate::init(cx);
        });
        cx.update(crate::tests::no_servers);
        let launch = Launch {
            root: Some(dir.path().to_owned()),
            file: None,
        };
        let (workbench, cx) = cx.add_window_view(move |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            Workbench::new(launch, theme, EditorSettings::default(), window, cx)
        });
        cx.run_until_parked();
        let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
        panel.update(cx, |panel, cx| {
            assert!(!panel.git_repo);
            // The tree's ask, then a recheck held back.
            let (opening, recheck) = (panel.ask_repository(), panel.ask_repository());
            panel.repository_found(opening, true, cx);
            assert!(panel.git_repo, "the tree's answer, the recheck still out");
            panel.repository_found(recheck, false, cx);
            assert!(!panel.git_repo, "the recheck's answer");

            // The other way round: the older answer after the newer.
            let (older, newer) = (panel.ask_repository(), panel.ask_repository());
            panel.repository_found(newer, true, cx);
            panel.repository_found(older, false, cx);
            assert!(panel.git_repo, "an older answer after a newer one");
        });
    }

    /// The first statuses to land, before the column was reserved, reserve
    /// it and wait a frame, so a name moves with the column and never as
    /// they land.
    #[gpui::test]
    fn the_first_statuses_wait_for_the_column_to_be_drawn(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            fe_gpui::init(cx);
            crate::init(cx);
        });
        cx.update(crate::tests::no_servers);
        let launch = Launch {
            root: Some(dir.path().to_owned()),
            file: None,
        };
        let (workbench, cx) = cx.add_window_view(move |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            Workbench::new(launch, theme, EditorSettings::default(), window, cx)
        });
        cx.run_until_parked();
        let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
        panel.update(cx, |panel, cx| {
            assert!(!panel.git_repo);
            panel.set_git_statuses([(PathBuf::from("a.txt"), fe_git::ChangeKind::Modified)], cx);
            assert!(panel.git_repo, "the column is reserved at once");
            assert!(panel.git_files.is_empty(), "the statuses wait a frame");
            // Newer statuses replace the held ones.
            panel.set_git_statuses([(PathBuf::from("b.txt"), fe_git::ChangeKind::Modified)], cx);
            assert!(panel.git_files.is_empty());
        });
        fe_test_support::draw(cx);
        fe_test_support::draw(cx);
        panel.read_with(cx, |panel, _| {
            assert!(panel.git_files.contains_key(Path::new("b.txt")));
            assert_eq!(panel.git_files.len(), 1);
        });
    }

    /// Discovery and statuses both arriving before any render: the column
    /// is reserved, the statuses wait for the frame that draws it. A
    /// negative discovery while they are held leaves the column.
    #[gpui::test]
    fn discovery_and_statuses_before_a_render_and_a_negative_answer_while_held(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            fe_gpui::init(cx);
            crate::init(cx);
        });
        cx.update(crate::tests::no_servers);
        let launch = Launch {
            root: Some(dir.path().to_owned()),
            file: None,
        };
        let (workbench, cx) = cx.add_window_view(move |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            Workbench::new(launch, theme, EditorSettings::default(), window, cx)
        });
        cx.run_until_parked();
        let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
        panel.update(cx, |panel, cx| {
            assert!(!panel.git_repo);
            // Discovery says yes, and statuses follow, no render between.
            let asked = panel.ask_repository();
            panel.repository_found(asked, true, cx);
            assert!(panel.git_repo && !panel.column_drawn);
            panel.set_git_statuses([(PathBuf::from("a.txt"), fe_git::ChangeKind::Modified)], cx);
            assert!(panel.git_files.is_empty(), "held: no frame drew the column");
            // A negative answer while they are held.
            let asked = panel.ask_repository();
            panel.repository_found(asked, false, cx);
            assert!(panel.git_repo, "held statuses are evidence of a repository");
        });
        fe_test_support::draw(cx);
        fe_test_support::draw(cx);
        panel.read_with(cx, |panel, _| {
            assert!(panel.git_repo && panel.git_files.contains_key(Path::new("a.txt")));
        });
    }

    /// A release queued for a reservation that has since ended publishes
    /// nothing of the statuses held for the next: they wait for their own
    /// reservation's frame.
    #[gpui::test]
    fn a_release_queued_for_an_old_reservation_publishes_nothing_new(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            fe_gpui::init(cx);
            crate::init(cx);
        });
        cx.update(crate::tests::no_servers);
        let launch = Launch {
            root: Some(dir.path().to_owned()),
            file: None,
        };
        let (workbench, cx) = cx.add_window_view(move |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            Workbench::new(launch, theme, EditorSettings::default(), window, cx)
        });
        cx.run_until_parked();
        let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
        let modified = |name: &str| (PathBuf::from(name), fe_git::ChangeKind::Modified);
        panel.update(cx, |panel, cx| {
            panel.set_git_statuses([modified("a.txt")], cx)
        });
        // A frame draws the reservation and queues its release.
        fe_test_support::draw_frame(cx);
        panel.update(cx, |panel, cx| {
            assert_eq!(panel.git_held_queued, Some(panel.reservation));
            let old = panel.reservation;
            // The statuses are cleared and discovery removes the column.
            panel.set_git_statuses([], cx);
            let asked = panel.ask_repository();
            panel.repository_found(asked, false, cx);
            assert!(!panel.git_repo);
            // New statuses make a new reservation, undrawn.
            panel.set_git_statuses([modified("b.txt")], cx);
            assert!(panel.git_repo && !panel.column_drawn);
            // The old release runs before any frame: nothing is published.
            panel.show_held_statuses(old, cx);
            assert!(panel.git_files.is_empty(), "{:?}", panel.git_files);
            assert!(panel.git_held.is_some());
        });
        // Its own frame, then its own release.
        fe_test_support::draw(cx);
        fe_test_support::draw(cx);
        panel.read_with(cx, |panel, _| {
            assert!(panel.git_files.contains_key(Path::new("b.txt")));
        });
    }
}
