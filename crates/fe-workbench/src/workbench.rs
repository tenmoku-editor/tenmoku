//! The window shell: the editor panes, with the dock (the project panel,
//! search, the outline, the git changes or references) on the
//! rail's side and the bottom panel (Problems, the terminal and the Git
//! log) below.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    rc::Rc,
};

use fe_command::Value;
use fe_config::recent::{ProjectLocation, RemoteUnsupported};
use fe_editor::EditorModel;
use fe_git::ChangeKind;
use fe_gpui::{
    DiffView, EditorSettings, EditorTheme, EditorView,
    commands::{EditorViewEvent, RunCommand},
};
use fe_host::HostSet;
use fe_ui::{ROW_HEIGHT, UI_BODY};
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, WeakEntity, WeakFocusHandle, Window, WindowBounds, div, px,
};
use kiln_l10n::text;

use self::recent_picker::RecentPicker;
use self::workbench_chrome::terminal_dir;
use self::workbench_files::DetachedSaves;
pub(crate) use self::workbench_files::{Busy, resolved};
pub(crate) use self::workbench_palettes::Palette;
use crate::{
    ChatPanel, Dock, GitLogPanel, GitPanel, KEY_CONTEXT, MenuBarView, OutlinePanel, Pane, Picker,
    ProjectPanel, QuickOpen, ReferencesPanel, SearchPanel, StatusBar,
    auto_save::AutoSave,
    code_search::CodeSearch,
    config_problems::ConfigProblemsPicker,
    disk_sync::DiskSync,
    dock::{DockEvent, ProblemsPanel},
    extensions_picker::ExtensionsPicker,
    git::GitState,
    git_panel,
    go_to_line::GoToLine,
    language_picker::LanguagePicker,
    loader::{self, Opened},
    lsp::Lsp,
    nav::Nav,
    open,
    pane_toolbar::NavButtons,
    project_panel,
    setup_wizard::SetupWizard,
    start_page::StartPageView,
    terminal_panel::TerminalPanel,
    theme_picker::ThemePicker,
    title_bar,
    toolbar_picker::ToolbarPicker,
    trust::{self, TrustChanged},
};
use kiln::ViewCommands as _;
use kiln_shell::{
    DockPosition, DockState, DockView as _, ModalEvent, ModalLayer, PaneView as _, PanelId, Shell,
    Workspace, layout::LayoutStore,
};

/// What the workbench opens with.
pub struct Launch {
    /// The project panel's folder.
    pub root: Option<PathBuf>,
    /// A file to open in a tab: its path, and what [`loader::open`] made of
    /// it if it's done by now, a buffer or a large file's view. Without it,
    /// the tab shows the file loading until the host hands the read to
    /// [`Workbench::file_read`].
    pub file: Option<(PathBuf, Option<Opened>)>,
}

/// The launch for the command-line argument `arg`, made absolute: a
/// directory is the root, with no file; a file, or a missing path (a new
/// file, which saving creates), opens in a tab with its parent directory as
/// the root. No argument is no root and no tab.
pub fn resolve_launch(arg: Option<PathBuf>) -> Launch {
    let Some(arg) = arg else {
        return Launch {
            root: None,
            file: None,
        };
    };
    let path = std::path::absolute(&arg).unwrap_or(arg);
    if path.is_dir() {
        return Launch {
            root: Some(path),
            file: None,
        };
    }
    Launch {
        root: path.parent().map(Path::to_owned),
        file: Some((path, None)),
    }
}

/// The hosts a window on `location` works through (D § 5,
/// docs/decisions/j8wvgszah0-remote-development.md): this machine's for a
/// local location ([`local_hosts`]). There's no remote host yet, so a
/// remote location has none.
pub fn hosts_for(location: &ProjectLocation) -> Result<HostSet, RemoteUnsupported> {
    location.hosts(local_hosts)
}

/// This machine's hosts, as a local window works through them:
/// fe-project's ([`fe_project::local_hosts`]) with fe-terminal's
/// [`LocalPty`](fe_terminal_view::LocalPty) for terminals, and a project replace's
/// reads and writes beneath the folder it searched, which are the
/// workbench's own code ([`crate::search_panel::search_replace`]), and
/// programs looked up on the login shell's `PATH`
/// ([`crate::run_process::SystemLoginShell`]).
pub fn local_hosts() -> HostSet {
    let mut hosts = fe_project::local_hosts(std::sync::Arc::new(fe_terminal_view::LocalPty));
    hosts.fs = std::sync::Arc::new(crate::search_panel::search_replace::LocalProjectFs::new(
        hosts.fs,
    ));
    hosts.process = std::sync::Arc::new(fe_host::LocalProcess::with_login_shell(
        std::sync::Arc::new(crate::run_process::SystemLoginShell),
    ));
    hosts
}

/// The saved layouts, in `dir` (`<state>/layouts`), of the windows on the
/// canonical root folder `root`, or with no root, those of the windows a
/// launch with no argument opens: theirs are kept under the key of the
/// empty path, which no canonical root has, so their backups too are their
/// own ([`hot_exit`]).
pub fn window_layouts(dir: impl Into<PathBuf>, root: Option<&Path>) -> LayoutStore {
    let dir = dir.into();
    // Before this launch's first write there: its own files aren't earlier
    // use, for the first-run decision.
    fe_config::first_run::note_writing(&dir);
    LayoutStore::new(dir, root.unwrap_or(Path::new("")))
}

/// `path` with its `..` components gone, if it has any: resolved through
/// the file system up to the last of them, as opening the file resolves
/// them (`link/..` is the link's target's parent, not the link's), and
/// kept as it is after it, symbolic links and all. `None` when it has no
/// `..`, or the folder before the last one can't be resolved.
fn resolved_parents(path: &Path) -> Option<PathBuf> {
    let components: Vec<Component> = path.components().collect();
    let last = components
        .iter()
        .rposition(|component| *component == Component::ParentDir)?;
    let head: PathBuf = components[..=last].iter().collect();
    let tail: PathBuf = components[last + 1..].iter().collect();
    Some(dunce::canonicalize(head).ok()?.join(tail))
}

/// The workbench was re-rooted at the folder it carries, by
/// [`Workbench::set_root`], for whatever indexes the root to follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootChanged(pub PathBuf);

/// The workbench's folder was closed, by [`Workbench::close_folder`]: it
/// has no root now, for whatever follows the root to let it go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootClosed;

pub struct Workbench {
    panel: Entity<ProjectPanel>,
    dock: Entity<Dock>,
    /// The bottom panel, the terminal's dock: Problems, the terminal and
    /// the Git log under its own tab strip, at the bottom unless moved,
    /// hidden at launch.
    terminal_dock: Entity<kiln_shell::Dock>,
    terminal: Entity<TerminalPanel>,
    /// To the terminal's shell exiting, to the bottom dock hiding a tool
    /// window with focus in it, and to the bottom dock showing, hiding or
    /// switching, which the sidebar's foot buttons follow.
    _terminal: [Subscription; 3],
    /// Whether a window key brought focus to the bottom panel's tool
    /// window (Problems, Runs, the terminal or the Git log) from the sidebar, so
    /// up goes back there ([`crate::dock_leave`]): until focus leaves any
    /// of them, which the subscriptions hear.
    pub(crate) bottom_from_sidebar: bool,
    _bottom_tools: [Subscription; 5],
    /// To focus leaving a sidebar panel moved to the bottom panel that a
    /// window key brought focus to, which ends `bottom_from_sidebar` too.
    pub(crate) bottom_watch: Option<Subscription>,
    /// Reads the recent list again for a shown Start page when it changes.
    _recents: Subscription,
    /// The window's shell around the panes, which it keeps in step: their
    /// group, the active one, a pane emptied closing, tabs dropped moving.
    workspace: Entity<Workspace<Pane>>,
    /// The workspace's active pane, which files open in, as last followed;
    /// its active tab is the active editor.
    active: Entity<Pane>,
    /// The pane the workspace makes a restored layout's panes like.
    template: Rc<RefCell<WeakEntity<Pane>>>,
    /// To the workspace's events and its notifications.
    _workspace: [Subscription; 2],
    /// Per pane: its toolbar's requests.
    toolbar_requests: HashMap<EntityId, Subscription>,
    /// Per pane: its find bar's rename questions and requests.
    find_renames: HashMap<EntityId, Subscription>,
    /// Calls of [`Workbench::move_tab`] and tabs dropped on a pane, which
    /// the workspace moves.
    #[cfg(test)]
    pub(crate) moves: usize,
    /// Per pane: tabs dropped on it, counted in `moves`.
    #[cfg(test)]
    drops: HashMap<EntityId, Subscription>,
    /// Per open editor: the editor, held until its tab's close is seen
    /// here, its notifications, passed on to the editors that share its
    /// buffer, and its jumps, recorded in the navigation history.
    editors: HashMap<EntityId, (Entity<EditorView>, [Subscription; 2])>,
    /// Per pane, the file the project panel last opened there, until its
    /// editor shows (an open can wait behind a Save As): for vim's normal
    /// mode then ([`Workbench::open_from_tree`]).
    tree_opens: HashMap<EntityId, (PathBuf, Subscription)>,
    /// `workbench.preview_tabs`: whether a file clicked once in the
    /// project panel opens in a preview tab.
    preview_tabs: bool,
    /// Whether locals and parameters are drawn in rainbow colours
    /// ([`crate::rainbow_variables`]): off until a setting turns it on.
    pub(crate) rainbow_variables: bool,
    /// Hands the editors still saving to [`DetachedSaves`] as the
    /// workbench goes, with its window.
    _release: Subscription,
    /// Editors notified because an editor sharing their buffer was, so their
    /// own notification isn't passed back.
    echoes: HashSet<EntityId>,
    quick_open: Entity<Picker<QuickOpen>>,
    language_picker: Entity<Picker<LanguagePicker>>,
    /// The config files' problems, shown by `workbench.show_config_problems`.
    pub(crate) config_problems: Entity<Picker<ConfigProblemsPicker>>,
    /// To kiln's config diagnostics, which the status bar shows.
    _config_problems: Subscription,
    go_to_line: Entity<Picker<GoToLine>>,
    /// The recent folders and files, shown by `workbench.open_recent`.
    recent_picker: Entity<Picker<RecentPicker>>,
    /// The color themes, shown by `theme.select`.
    theme_picker: Entity<Picker<ThemePicker>>,
    /// The installed extensions, shown by `workbench.show_extensions`.
    extensions_picker: Entity<Picker<ExtensionsPicker>>,
    /// The workspace's shell: the chrome, the dock, the status bar and the
    /// palettes' modal layer, around the panes.
    shell: Entity<Shell>,
    /// The shell's modal layer, which shows the palettes.
    modals: Entity<ModalLayer>,
    /// The palette that shows, if one does: the modal layer's, as of its
    /// last change.
    pub(crate) palette: Option<Palette>,
    /// Go to definition, workspace symbols, back and forward.
    pub(crate) nav_state: Nav,
    /// Ask the Codebase's index, built when first asked for.
    pub(crate) code_search: CodeSearch,
    status_bar: Entity<StatusBar>,
    status_bar_visible: bool,
    /// The menu bar drawn in the window, where the platform has no native
    /// one: see [`Workbench::set_menu_bar`].
    menu_bar: Option<Entity<MenuBarView>>,
    /// Stands in for the platform's client-side decorations: the test
    /// platform's windows only have server-side ones.
    #[cfg(test)]
    pub(crate) client_tiling: Option<gpui::Tiling>,
    /// The text style the workspace's content inherits, as the last frame
    /// drew it.
    #[cfg(test)]
    pub(crate) content_text_style: std::rc::Rc<std::cell::RefCell<Option<gpui::TextStyle>>>,
    /// The text style the overlays over the workspace (the setup sheet, the
    /// toasts) inherit, as the last frame drew it.
    #[cfg(test)]
    pub(crate) overlay_text_style: std::rc::Rc<std::cell::RefCell<Option<gpui::TextStyle>>>,
    /// The folder the workbench is rooted at, if any.
    pub(crate) root: Option<PathBuf>,
    /// Where the root is: `root` as a location, on the machine `hosts` are
    /// for.
    pub(crate) location: Option<ProjectLocation>,
    /// The hosts the window's files are read, written, listed, watched and
    /// searched through, chosen from its location ([`hosts_for`]) when it
    /// opens. A new root on the same machine keeps them.
    pub(crate) hosts: HostSet,
    /// The editor whose file the project panel last revealed.
    revealed: Option<EntityId>,
    /// SQL editors' flags and connections ([`crate::sql_run`]).
    pub(crate) sql: crate::sql_run::SqlState,
    /// The launch file the host is reading, and the pane it opens in, until
    /// [`Workbench::file_read`] hands it over.
    launch_read: Option<(PathBuf, WeakEntity<Pane>)>,
    /// Whether the open panel shows: it doesn't block the window, and
    /// another isn't shown until it's answered.
    prompting: bool,
    /// The follow of the extension language servers waiting on consent,
    /// which asks about them.
    _consent_prompt: crate::lsp_consent_prompt::ConsentPrompt,
    /// The follow of the plugins waiting on a grant, which asks about them.
    _plugin_prompt: crate::plugin_host::PluginPrompt,
    /// The root's workspace trust.
    pub(crate) trust: kiln_shell::trust::RootTrust,
    /// The root's language servers.
    pub(crate) lsp: Lsp,
    /// What runs the external formatters ([`crate::external_format`]).
    pub(crate) format_runner: Rc<dyn crate::external_format::Runner>,
    /// To the project panel's events: replaced with it on a new root.
    root_subscription: Subscription,
    /// To the Changes panel's events: replaced with it on a new root.
    changes_subscription: Subscription,
    /// The config service's watch on the root's settings file: replaced
    /// on a new root.
    root_settings: Option<kiln::platform::config::FileWatch>,
    /// The root's git status, kept live in the Changes panel and the open
    /// editors' diff bases: replaced on a new root.
    git: Entity<GitState>,
    _rail: Subscription,
    /// To the sidebar's dock and the terminal's: their changes (a toggle, a
    /// drag of an edge, another panel shown) ask the workspace to save the
    /// layout, as its own docks do.
    _docks: [Subscription; 2],
    /// To the modal layer's palettes coming and going.
    _modals: Subscription,
    /// To the status bar, whose vim line shows in its place even while
    /// it's hidden, and gives the host commands typed on it.
    _status_bar: [Subscription; 2],
    /// The window's toasts, over the panes at the bottom right.
    pub(crate) toasts: Entity<toast::ToastLayer>,
    /// The notification inbox's popup, opened from the status bar's bell.
    pub(crate) inbox: Entity<notification_inbox_view::NotificationInboxView>,
    /// The builds, tests and scripts run here ([`crate::runs`]).
    pub(crate) runs: Entity<crate::runs::Runs>,
    /// The bottom panel's list of them ([`crate::runs_panel`]).
    pub(crate) runs_panel: Entity<crate::runs_panel::RunsPanel>,
    /// The bottom panel's Debug tool window ([`crate::debug_panel`]).
    pub(crate) debug_panel: Entity<crate::debug_panel::DebugPanel>,
    /// A remote window's Ports tab in the bottom panel
    /// ([`crate::ports_panel`]), once it has joined its host's link, and
    /// what clears `bottom_from_sidebar` as focus leaves it.
    pub(crate) ports_panel: Option<(Entity<crate::ports_panel::PortsPanel>, Subscription)>,
    /// What's going on in the background, the runs' among it
    /// ([`crate::operations`]).
    pub(crate) operations: Entity<crate::operations::Operations>,
    /// What the panes' toolbar crumbs and "…" list.
    toolbar_picker: Entity<Picker<ToolbarPicker>>,
    /// Whether the panes show their toolbars.
    breadcrumbs: bool,
    nav: NavButtons,
    /// HEAD's branch for the title bar, or its short id when detached;
    /// none outside a repository.
    title_branch: Option<SharedString>,
    /// The upstream of the branch the title bar shows, which its tooltip
    /// names (`git_branch`).
    title_upstream: crate::title_bar::Tracking,
    /// Whether the title bar is the unified one Tenmoku draws, which has
    /// the agents chip and the run widget; else the `agents` status item
    /// does, and the debug toolbar floats over the panes
    /// ([`crate::debug_toolbar`]).
    pub(crate) own_title_bar: bool,
    /// What the active pane's symbol chain was last worked out for: the
    /// pane, the editor, its caret and the outline: `None` if none can come
    /// (plain text, an unsupported language, a file too large), `Some(None)`
    /// while it's still to land, else its generation.
    chain_key: Option<(EntityId, EntityId, usize, Option<Option<u64>>)>,
    /// To the outline, so a landed outline updates the crumbs.
    _outline: Subscription,
    #[cfg(test)]
    pub(crate) chains_computed: usize,
    /// Times the nav buttons' state was pushed into the panes.
    #[cfg(test)]
    pub(crate) nav_pushes: usize,
    /// Every command the workbench was dispatched, oldest first.
    #[cfg(test)]
    pub(crate) commands_run: Vec<fe_command::Invocation>,
    /// The id of the window's saved layout, once the host gives it one:
    /// the workspace saves it ([`Workspace::set_layout`]).
    layout_id: Option<u64>,
    /// A restored layout's items are still being read, as the workspace's
    /// are ([`Workspace::restoring`]): the workbench takes up its editors
    /// once they're in.
    restoring: bool,
    /// The paths with `..` in them a restored layout saved its files by,
    /// which their editors leave for the paths resolved
    /// ([`Workbench::note_restored_paths`]).
    restored_aliases: HashSet<PathBuf>,
    /// fastedit's own keys in the saved layout.
    layout_keys: Rc<LayoutKeys>,
    /// Keeps the window's bounds in [`LayoutKeys`].
    _bounds: Subscription,
    /// The open buffers' backups, once the window has a layout.
    hot_exit: hot_exit::HotExit,
    /// Keeps the open buffers in step with their files on disk.
    pub(crate) disk_sync: DiskSync,
    /// Saves changed buffers as `editor.auto_save` says.
    pub(crate) auto_save: AutoSave,
    /// An editor a problem opened in, left in vim's insert or replace mode,
    /// and the problem's start: see [`Workbench::land_problem`].
    pub(crate) problem_landing: Option<(WeakEntity<EditorView>, usize)>,
    /// The changeset the AI Changes panel lists, one at a time: lane 1's
    /// newest turn, or a refactor preview.
    pub(crate) ai_changes: Option<crate::ai_changes_panel::AiChanges>,
    /// The window's lanes, the chat's lane 1 first, and their undecided
    /// work beyond the panel's turn.
    pub(crate) lanes: Entity<crate::lanes::LaneStore>,
    /// The editors shown outside the tabs, and what shows each: see
    /// [`Workbench::own_editor`].
    owned_editors: Vec<(WeakEntity<EditorView>, git_commands::Owner)>,
    /// The diff view whose left side had focus last: [`Self::active_editor`]
    /// is that side while it's the active item, else the right one.
    diff_left: Option<EntityId>,
    /// Runs the host commands vim's keys leave in the active editor:
    /// see [`Workbench::follow_vim_keys`].
    vim_keys: Option<(EntityId, Subscription)>,
    /// Every git op run and owned editor's host command, oldest first.
    #[cfg(test)]
    pub(crate) git_routed: Vec<git_commands::Routed>,
    /// How many times a pane has been made the active one, even the same
    /// pane again: what an ask that a round trip through another pane
    /// supersedes compares.
    pub(crate) activations: u64,
    /// Like [`Self::activations`], but advanced only where the workbench
    /// makes a pane active, synchronously, never by the workspace's queued
    /// [`WorkspaceEvent::ActiveChanged`]: what a link open captured in the
    /// same update as an activation compares.
    pub(crate) link_epoch: u64,
    /// The spelling squiggles in its editors.
    pub(crate) spelling: crate::spell_squiggles::Spelling,
    /// The keyword badges in its editors.
    pub(crate) todos: crate::todo_comments::Todos,
    /// The faint ground behind embedded languages in its editors.
    pub(crate) embedded_shading: crate::embedded_shading::EmbeddedShading,
    /// The checks of the open ignore files.
    pub(crate) ignore_diagnostics: crate::ignore_diagnostics::IgnoreDiagnostics,
    /// Zen Mode: see [`zen_mode`].
    pub(crate) zen: zen_mode::ZenMode,
    /// The setup wizard's sheet over the window, while it shows.
    setup: Option<Entity<SetupWizard>>,
    /// The Start page, which the active pane shows while no tab is open in
    /// the window: see [`crate::start_page`].
    start_page: Entity<StartPageView>,
    /// `workbench.start_page`: whether the Start page shows at all.
    start_page_on: bool,
    /// Whether the Start page showed, as last synced: it reads the recent
    /// list again each time it comes back.
    start_page_shown: bool,
}

impl EventEmitter<RootChanged> for Workbench {}
impl EventEmitter<RootClosed> for Workbench {}
impl EventEmitter<TrustChanged> for Workbench {}

/// A hook the app installs to run once after each frame the window draws:
/// the initial frame, a frame a child view asked for, and one the platform
/// forced alike, and never before the draw. [`Workbench`] renders on every
/// frame (it is the window's root), and defers the hook from there past
/// the draw and present. Nothing installed costs one global lookup a frame;
/// an idle window draws no frames, so the hook never runs.
#[derive(Clone)]
pub struct AfterFrame(pub Rc<AfterFrameHook>);

/// What an [`AfterFrame`] runs.
pub type AfterFrameHook = dyn Fn(&mut Window, &mut App);

impl gpui::Global for AfterFrame {}

/// What runs Install/Uninstall 'tenmoku' Command in PATH: the app sets it
/// ([`Workbench::set_shell_command_handler`]), as the work is the binary's.
/// The argument is whether to install.
#[derive(Clone, Copy)]
struct ShellCommandHandler(fn(bool, &mut App));

impl gpui::Global for ShellCommandHandler {}

pub(crate) fn run_shell_command(install: bool, cx: &mut App) {
    if let Some(handler) = cx.try_global::<ShellCommandHandler>().copied() {
        (handler.0)(install, cx);
    }
}

impl Workbench {
    /// The root's git state's id: a new root replaces it, so work for a
    /// root tells by it whether that's still the root.
    pub(crate) fn git_id(&self) -> EntityId {
        self.git.entity_id()
    }

    /// Sets what the Install and Uninstall 'tenmoku' Command in PATH
    /// commands run: `handler(install, cx)`.
    pub fn set_shell_command_handler(cx: &mut App, handler: fn(bool, &mut App)) {
        cx.set_global(ShellCommandHandler(handler));
    }

    /// Shows a toast in the active window, else the first open, from
    /// anywhere: `level` picks info, warning or error (`Debug` and `Trace`
    /// show as info); `detail` is a second, quieter line.
    pub fn notify(cx: &mut App, level: log::Level, message: String, detail: Option<String>) {
        let level = match level {
            log::Level::Error => toast::Level::Error,
            log::Level::Warn => toast::Level::Warning,
            _ => toast::Level::Info,
        };
        let mut toast = toast::Toast::new(level, message);
        toast.detail = detail;
        toast::show(cx, toast);
    }

    /// Opens `launch`. `settings` configure the editors it opens (tab size,
    /// soft wrap); `window` is where file rows open their tabs. Nothing
    /// touches the file system on this thread: the project panel lists
    /// in the background. Its files are this machine's ([`hosts_for`] a
    /// local location).
    pub fn new(
        launch: Launch,
        theme: EditorTheme,
        settings: EditorSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_hosts(launch, local_hosts(), theme, settings, window, cx)
    }

    /// [`Self::new`], with its files read, written, listed, watched and
    /// searched, and its runs, tests, builds and test lenses' programs run,
    /// through `hosts`, which must be the hosts of the launch root's
    /// machine: this one's, the root a local location.
    pub fn with_hosts(
        launch: Launch,
        hosts: HostSet,
        theme: EditorTheme,
        settings: EditorSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let location = launch.root.clone().map(ProjectLocation::Local);
        Self::with_location(launch, location, hosts, theme, settings, window, cx)
    }

    /// [`Self::with_hosts`], its root at `location`, whose machine `hosts`
    /// are for, the launch's root being the path there. A remote location's
    /// window offers no AI chat or agents (D § 10,
    /// docs/decisions/j8wvgszah0-remote-development.md): its dock has no
    /// Agents, Chat or AI Changes panel, their commands are hidden from the
    /// palette (its key context has no `ai` flag), and running one
    /// shows a notice ([`Self::refuse_remote`]). A local window opened with
    /// the AI features off ([`crate::set_ai_features`]) has no Agents or
    /// Chat panel either, and the same for their commands.
    pub fn with_location(
        launch: Launch,
        location: Option<ProjectLocation>,
        hosts: HostSet,
        theme: EditorTheme,
        settings: EditorSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let remote = location.as_ref().is_some_and(ProjectLocation::is_remote);
        // At startup, and for a window opened after the last one closed, which
        // no reload reached. With no settings service, as in most test apps,
        // the installed set stays.
        if let Some(global) = cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>() {
            Self::install_icon_theme(global.settings().workbench.icon_theme, cx);
        }
        let format_on_save = settings.format_on_save;
        let code_actions_on_save = settings.code_actions_on_save.clone();
        let inlay_hints = settings.inlay_hints;
        let closing_hints = (
            settings.closing_brace_hints,
            settings.closing_brace_hints_min_rows,
        );
        let code_lens = settings.code_lens;
        let links = settings.links;
        let color_decorators = settings.color_decorators;
        let default_color_decorators = settings.default_color_decorators;
        let lightbulb = settings.lightbulb;
        let linked_editing = settings.linked_editing;
        let (format_on_type, format_on_paste) = (settings.format_on_type, settings.format_on_paste);
        let inline_blame = settings.inline_blame;
        let underline_reassigned = settings.underline_reassigned;
        let rainbow_variables = settings.rainbow_variables;
        let spelling = crate::spell_squiggles::Spelling::new(&settings);
        let todos = crate::todo_comments::Todos::new(&settings);
        let embedded_shading = crate::embedded_shading::EmbeddedShading::new(&settings);
        let auto_save = AutoSave::new(&settings, window, cx);
        let root = launch.root.clone();
        let launch_root = launch.root.clone();
        let as_folder = launch.file.is_none();
        let launch_read = match &launch.file {
            Some((path, None)) => Some(path.clone()),
            _ => None,
        };
        let pty = hosts.pty.clone();
        let terminal =
            cx.new(|cx| TerminalPanel::new(terminal_dir(&launch), pty, remote, &theme, cx));
        let problems = cx.weak_entity();
        let problems = cx.new(|cx| ProblemsPanel::new(problems, &theme, cx));
        let workbench = cx.weak_entity();
        let git_log = cx.new(|cx| GitLogPanel::new(workbench, cx));
        let runs = cx.new(|_| crate::runs::Runs::default());
        let workbench = cx.weak_entity();
        let runs_panel =
            cx.new(|cx| crate::runs_panel::RunsPanel::new(&runs, workbench, window, cx));
        let workbench = cx.weak_entity();
        let debug_panel = cx.new(|cx| crate::debug_panel::DebugPanel::new(workbench, cx));
        let terminal_dock = cx.new(|cx| {
            // Its tool windows are shown by the sidebar's foot buttons and
            // their commands, so it draws no rail of its own: its tabs, in
            // the design's order.
            let state = DockState::new(DockPosition::Bottom)
                .without_rail()
                .with_tabs()
                .transfer_group(crate::dock::TOOL_WINDOWS)
                .size(crate::dock::BOTTOM_PANEL_HEIGHT)
                .shortcut_contexts([KEY_CONTEXT, fe_gpui::KEY_CONTEXT]);
            let mut dock = kiln_shell::Dock::with_state(state);
            dock.add_panel(problems.clone(), cx);
            dock.add_panel(runs_panel.clone(), cx);
            dock.add_panel(debug_panel.clone(), cx);
            dock.add_panel(terminal.clone(), cx);
            dock.add_panel(git_log.clone(), cx);
            dock.dock_mut().set_visible(false);
            dock
        });
        let terminal_subscriptions = Self::follow_terminal(&terminal, &terminal_dock, window, cx);
        let bottom_tools = [
            (crate::dock::PROBLEMS_BUTTON, problems.focus_handle(cx)),
            (crate::dock::RUNS_BUTTON, runs_panel.focus_handle(cx)),
            (crate::dock::DEBUG_BUTTON, debug_panel.focus_handle(cx)),
            (crate::dock::TERMINAL_BUTTON, terminal.focus_handle(cx)),
            (crate::dock::GIT_LOG_BUTTON, git_log.focus_handle(cx)),
        ];
        // Moved to the sidebar, a tool window's focus isn't the bottom
        // panel's.
        let bottom_tools = bottom_tools.map(|(id, focus)| {
            cx.on_focus_out(&focus, window, move |workbench, _, _, cx| {
                if workbench.place_of(PanelId(id), cx) == crate::dock::Place::Bottom {
                    workbench.bottom_from_sidebar = false;
                }
            })
        });
        let panel = cx.new(|cx| {
            let show_ignored = project_panel::show_ignored(cx);
            ProjectPanel::with_hosts(launch.root, show_ignored, hosts.clone(), cx)
        });
        let owner = cx.entity_id();
        let pane = cx.new(|cx| {
            let mut pane = Pane::new(theme, settings, cx);
            pane.owned_by(owner);
            match launch.file {
                None => {}
                Some((path, Some(Opened::Text(buffer)))) => pane.add(
                    EditorModel::new(loader::buffer_or_new(buffer), Some(path)),
                    cx,
                ),
                Some((_, Some(Opened::Large { view, index }))) => pane.add_viewer(view, index, cx),
                Some((path, Some(Opened::Image))) => pane.add_image_viewer(path, cx),
                Some((path, Some(Opened::Pdf))) => pane.add_pdf_notice(path, cx),
                Some((_, Some(Opened::Binary { view }))) => pane.add_hex_viewer(view, cx),
                Some((path, None)) => pane.opening(path, cx),
            }
            pane
        });
        let outline = cx.new(|cx| OutlinePanel::new(cx));
        let changes = cx.new(|cx| GitPanel::new(root.clone(), cx));
        let references = cx.weak_entity();
        let references = cx.new(|cx| ReferencesPanel::new(references, cx));
        // On the side `workbench.rail` names; the window's own settings,
        // once loaded, move it if theirs differ (`reload_settings`).
        let rail = (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
            .map_or_else(Default::default, |global| global.settings().workbench.rail);
        let sidebar = crate::dock::rail_position(rail);
        // Made before anything else reads them; the Agents panel lists them.
        let lanes = cx.new(|_| crate::lanes::LaneStore::new());
        // A local window's with the AI features on: the AI isn't offered in
        // a remote one, nor with them off.
        let ai = (!remote && crate::ai_features::enabled(cx)).then(|| {
            let workbench = cx.weak_entity();
            crate::dock::AiPanels {
                agents: cx.new(|cx| crate::agents_panel::AgentsPanel::new(&lanes, workbench, cx)),
                // Its key is read when it first draws, not now.
                chat: cx.new(|cx| ChatPanel::new(window, cx)),
            }
        });
        let dock = cx.new(|cx| {
            let search =
                cx.new(|cx| SearchPanel::new(root.clone(), hosts.clone(), pane.downgrade(), cx));
            Dock::new(
                sidebar,
                panel.clone(),
                search,
                outline.clone(),
                changes.clone(),
                ai,
                remote,
                git_log,
                references,
                problems,
                cx,
            )
        });
        // The bottom panel's tool windows are at the rail's foot, their
        // buttons following the bottom dock (`follow_terminal`).
        let git = Self::new_git(root.clone(), &changes, cx);
        let quick_open = Self::new_quick_open(root, pane.downgrade(), cx);
        Self::host_quick_open(&quick_open, &hosts, cx);
        // A rail click runs the op its panel's key would, or hides the dock;
        // a foot button's, its tool window's command, or hides the bottom
        // dock showing it.
        let rail = cx.subscribe_in(
            &dock,
            window,
            |workbench, dock, event, window, cx| match *event {
                DockEvent::Rail(panel) => {
                    let op = dock.read(cx).rail_op(panel);
                    workbench.run_dock_op(op, window, cx);
                }
                DockEvent::Action(id, command) => {
                    workbench.bottom_button_clicked(id, command, window, cx)
                }
                DockEvent::Dropped(panel, from, target) => {
                    workbench.tool_window_dropped(panel, from, target, window, cx)
                }
            },
        );
        let root_subscription = Self::follow_root(&panel, window, cx);
        let changes_subscription = Self::follow_changes(&changes, window, cx);
        let language_picker = cx.new(|cx| {
            Picker::new(
                LanguagePicker::new(),
                text!("workbench-workbench-language-placeholder"),
                fe_ui::ui_theme(cx),
                cx,
            )
        });
        let config_problems = cx.weak_entity();
        let config_problems = cx.new(|cx| {
            let delegate = ConfigProblemsPicker::new(config_problems);
            Picker::new(
                delegate,
                text!("workbench-workbench-config-problems-placeholder"),
                fe_ui::ui_theme(cx),
                cx,
            )
        });
        let go_to_line = cx.new(|cx| {
            let delegate = GoToLine::new();
            Picker::new(
                delegate,
                text!("workbench-workbench-go-to-line-placeholder"),
                fe_ui::ui_theme(cx),
                cx,
            )
        });
        let toolbar_picker = cx.new(|cx| {
            let delegate = ToolbarPicker::new();
            Picker::new(
                delegate,
                text!("workbench-workbench-toolbar-placeholder"),
                fe_ui::ui_theme(cx),
                cx,
            )
        });
        let recent = cx.weak_entity();
        let recent_picker = cx.new(|cx| {
            let delegate = RecentPicker::new(recent);
            Picker::new(
                delegate,
                text!("workbench-workbench-recent-placeholder"),
                fe_ui::ui_theme(cx),
                cx,
            )
        });
        let theme_picker = cx.new(|cx| {
            Picker::new(
                ThemePicker::new(),
                text!("workbench-workbench-theme-placeholder"),
                fe_ui::ui_theme(cx),
                cx,
            )
        });
        let extensions_picker = cx.new(|cx| {
            Picker::new(
                ExtensionsPicker::new(),
                text!("workbench-workbench-extensions-placeholder"),
                fe_ui::ui_theme(cx),
                cx,
            )
        });
        // A file's folder is only the root it opens in, not one opened. A
        // remote root is the host's path, recorded as its location when the
        // window joins its host ([`crate::attach_remote`]).
        if let Some(root) = launch_root.clone().filter(|_| as_folder && !remote) {
            recent_picker::record(root, true, cx);
        }
        let nav_state = Nav::new(launch_root.clone(), cx);
        let code_search = CodeSearch {
            live: (CodeSearch::new(launch_root.clone()).live)
                .on_progress(crate::ask_picker::index_progressed),
        };
        let status_bar = cx.new(|_| StatusBar::new());
        let toasts = cx.new(|cx| toast::ToastLayer::new(window, cx));
        let inbox = cx.new(|cx| {
            notification_inbox_view::NotificationInboxView::new(
                toasts.clone(),
                status_bar.downgrade(),
                window,
                cx,
            )
        });
        let operations = cx.new(|cx| crate::operations::Operations::new(&runs, cx));
        status_bar.update(cx, |bar, cx| {
            bar.set_operations(operations.clone(), window, cx)
        });
        // A restored layout's panes are made like a pane of the workbench's.
        let template = Rc::new(RefCell::new(pane.downgrade()));
        let workspace = cx.new(|cx| {
            let template = template.clone();
            let new_pane = move |_: &mut Window, cx: &mut App| {
                let template = (template.borrow().upgrade()).expect("a pane to restore beside");
                template.update(cx, |pane, cx| cx.new(|cx| pane.new_peer(cx)))
            };
            Workspace::new(KEY_CONTEXT, pane.clone(), new_pane, window, cx)
                .title(fe_config::APP_NAME)
        });
        let shell = workspace.read(cx).shell().clone();
        shell.update(cx, |shell, cx| {
            // The chrome is the host's to turn on (`set_title_bar` and the
            // like); the text size is set around the workspace as it draws.
            shell.set_title_bar(false, cx);
            shell.set_menu_bar(None, cx);
            shell.set_window_frame(false, cx);
            shell.set_title(
                title_bar::window_name(location.as_ref(), launch_root.as_deref()),
                cx,
            );
            shell.set_dock(sidebar, Some(dock.clone().into()), cx);
            shell.set_dock(DockPosition::Bottom, Some(terminal_dock.clone().into()), cx);
            shell.set_status_bar(Some(status_bar.clone().into()), cx);
        });
        let workspace_events = cx.subscribe_in(&workspace, window, Self::workspace_event);
        let workspace_changed = cx.observe_in(&workspace, window, |workbench, _, window, cx| {
            workbench.follow_workspace(window, cx)
        });
        let modals = shell.read(cx).modals().clone();
        let status_bar_changed = cx.observe(&status_bar, |workbench, _, cx| {
            workbench.show_status_bar(cx);
        });
        // `:w`, `:q` and the like, typed on the vim line.
        let vim_host_commands =
            cx.subscribe_in(&status_bar, window, |workbench, _, event, window, cx| {
                let command = event.command.clone();
                workbench.run_vim_host_command(&event.editor, command, window, cx);
            });
        // The layer hides a palette that's dismissed or left.
        let modals_changed = cx.subscribe(&modals, |workbench, _, event, cx| {
            workbench.palette = match *event {
                ModalEvent::Shown(id) => Palette::of(id),
                ModalEvent::Dismissed(id) if workbench.palette == Palette::of(id) => None,
                ModalEvent::Dismissed(_) => workbench.palette,
            };
            cx.notify();
        });
        // A panel made since a layout placed it in the bottom panel, as
        // History is on first use, goes there.
        let docks = [
            cx.observe(&dock, |workbench, _, cx| {
                workbench.settle_placements(cx);
                // The terminal replaced or hidden in the sidebar drops the
                // sessions waiting for it.
                workbench.drop_hidden_terminal_requests(cx);
                workbench.layout_keys_changed(cx)
            }),
            cx.observe(&terminal_dock, |workbench, _, cx| {
                workbench.layout_keys_changed(cx)
            }),
        ];
        let layout_keys = Rc::new(LayoutKeys {
            sidebar: dock.clone(),
            terminal: terminal_dock.clone(),
            shell: shell.clone(),
            breadcrumbs: Cell::new(true),
            bounds: Cell::new(Some(window.window_bounds())),
            zen_sidebar: Cell::new(None),
            root: std::cell::RefCell::new(launch_root.clone()),
            run_tasks: Default::default(),
        });
        workspace.update(cx, |workspace, _| {
            let keys = layout_keys.clone();
            workspace.on_save(move |cx| keys.save(cx));
            let keys = layout_keys.clone();
            workspace.on_restore(move |entry, _, cx| keys.restore(entry, cx));
        });
        let bounds = cx.observe_window_bounds(window, |workbench, window, _| {
            (workbench.layout_keys.bounds).set(Some(window.window_bounds()))
        });
        let format_host = hosts.process.clone();
        let mut workbench = Self {
            panel,
            dock,
            terminal_dock,
            terminal,
            _terminal: terminal_subscriptions,
            bottom_from_sidebar: false,
            _bottom_tools: bottom_tools,
            bottom_watch: None,
            _recents: cx.observe_global::<recent_picker::Changes>(|workbench, cx| {
                if workbench.start_page_shown {
                    workbench.start_page.update(cx, |page, cx| page.reload(cx));
                }
            }),
            workspace,
            active: pane.clone(),
            template,
            _workspace: [workspace_events, workspace_changed],
            toolbar_requests: HashMap::new(),
            find_renames: HashMap::new(),
            #[cfg(test)]
            moves: 0,
            #[cfg(test)]
            drops: HashMap::new(),
            editors: HashMap::new(),
            tree_opens: HashMap::new(),
            preview_tabs: (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
                .is_none_or(|global| global.settings().workbench.preview_tabs),
            rainbow_variables,
            start_page_on: (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
                .is_none_or(|global| global.settings().workbench.start_page),
            start_page_shown: false,
            start_page: {
                let workbench = cx.weak_entity();
                cx.new(|cx| StartPageView::new(workbench, cx))
            },
            _release: cx.on_release(|workbench, cx| {
                let editors = workbench.editors.drain().map(|(_, (editor, _))| editor);
                DetachedSaves::keep(editors, cx);
            }),
            echoes: HashSet::new(),
            quick_open,
            language_picker,
            config_problems,
            _config_problems: Self::follow_config_problems(window, cx),
            go_to_line,
            recent_picker,
            theme_picker,
            extensions_picker,
            shell,
            modals,
            palette: None,
            nav_state,
            code_search,
            status_bar,
            status_bar_visible: true,
            menu_bar: None,
            #[cfg(test)]
            client_tiling: None,
            #[cfg(test)]
            content_text_style: Default::default(),
            #[cfg(test)]
            overlay_text_style: Default::default(),
            location,
            root: launch_root.clone(),
            hosts,
            revealed: None,
            sql: Default::default(),
            launch_read: launch_read.map(|path| (path, pane.downgrade())),
            prompting: false,
            _consent_prompt: crate::lsp_consent_prompt::ConsentPrompt::new(window, cx),
            _plugin_prompt: crate::plugin_host::PluginPrompt::new(window, cx),
            trust: kiln_shell::trust::RootTrust::new(trust::prompt()),
            lsp: Lsp::new(),
            format_runner: Rc::new(crate::external_format::HostRunner::new(format_host)),
            root_subscription,
            changes_subscription,
            root_settings: Self::watch_root_settings(launch_root.as_deref(), cx),
            git,
            _rail: rail,
            _docks: docks,
            _modals: modals_changed,
            _status_bar: [status_bar_changed, vim_host_commands],
            toasts,
            inbox,
            runs,
            runs_panel,
            debug_panel,
            ports_panel: None,
            operations,
            toolbar_picker,
            breadcrumbs: true,
            nav: NavButtons::default(),
            title_branch: None,
            title_upstream: crate::title_bar::Tracking::Detached,
            own_title_bar: false,
            chain_key: None,
            _outline: cx.observe(&outline, |_, _, cx| cx.notify()),
            #[cfg(test)]
            chains_computed: 0,
            #[cfg(test)]
            nav_pushes: 0,
            #[cfg(test)]
            commands_run: Vec::new(),
            layout_id: None,
            restoring: false,
            restored_aliases: HashSet::new(),
            layout_keys,
            _bounds: bounds,
            hot_exit: Default::default(),
            disk_sync: DiskSync::new(window, cx),
            auto_save,
            problem_landing: None,
            ai_changes: None,
            lanes,
            owned_editors: Vec::new(),
            diff_left: None,
            vim_keys: None,
            #[cfg(test)]
            git_routed: Vec::new(),
            activations: 0,
            link_epoch: 0,
            spelling,
            todos,
            embedded_shading,
            ignore_diagnostics: Default::default(),
            zen: zen_mode::ZenMode::new(cx),
            setup: None,
        };
        // Under test, the chrome's window moves are recorded, not made.
        #[cfg(test)]
        title_bar::record_requests(cx);
        // The chip and the status item follow the lanes Working.
        cx.observe(&workbench.lanes, |workbench, _, cx| {
            workbench.sync_agents_status(cx);
            cx.notify();
        })
        .detach();
        workbench.pane_added(&pane, window, cx);
        workbench.track_editors(cx);
        workbench.follow_file_associations(cx);
        workbench.follow_trust(window, cx);
        workbench.resolve_trust(workbench.root.clone(), as_folder, window, cx);
        workbench.lsp.format_on_save.set(format_on_save);
        *workbench.lsp.code_actions_on_save.borrow_mut() = code_actions_on_save;
        workbench.lsp.inlay_hints_on.set(inlay_hints);
        workbench.lsp.closing_hints.set(closing_hints);
        workbench.lsp.code_lens_on.set(code_lens);
        workbench.lsp.links_on.set(links);
        workbench.lsp.color_decorators_on.set(color_decorators);
        workbench.set_default_color_decorators(default_color_decorators, cx);
        workbench.lsp.lightbulb_on.set(lightbulb);
        workbench.lsp.linked_editing_on.set(linked_editing);
        workbench.lsp.format_on_type_on.set(format_on_type);
        workbench.lsp.format_on_paste_on.set(format_on_paste);
        workbench.start_lsp(window, cx);
        workbench.sync_config_problems(window, cx);
        crate::reassigned_underline::set_enabled(underline_reassigned, cx);
        if inline_blame {
            git_blame::set_line_blame(&mut workbench, true, cx);
        }
        workbench
    }

    /// Notes the paths with `..` in them that `entry`, a layout being
    /// restored, saved its editors' files by (a launch given `../x` keeps
    /// the `..`), in place of any noted before: the editors restored by
    /// them go by the paths resolved once they're tracked
    /// ([`Workbench::track_editors`]). A file opened by such a path since
    /// keeps it, a buffer of its own beside the file's.
    pub(super) fn note_restored_paths(&mut self, entry: &Value) {
        fn walk(value: &Value, found: &mut HashSet<PathBuf>) {
            if let Some(path) = value.get("state").and_then(|state| state.get("path"))
                && let Some(path) = path.as_str().map(Path::new)
                && path.components().any(|part| part == Component::ParentDir)
            {
                found.insert(path.to_owned());
            }
            match value {
                Value::Array(items) => items.iter().for_each(|item| walk(item, found)),
                Value::Object(map) => map.values().for_each(|item| walk(item, found)),
                _ => {}
            }
        }
        self.restored_aliases.clear();
        if let Some(panes) = entry.get("panes") {
            walk(panes, &mut self.restored_aliases);
        }
    }

    /// Observes each open editor, and stops observing closed ones. A newly
    /// observed editor restored by a path with `..` in it
    /// ([`Workbench::note_restored_paths`]) goes by the path resolved
    /// ([`resolved_parents`]), as the file opened from the tree does. Its
    /// file, if it has one, is recorded as opened recently, and it gets its
    /// diff base. The problems are listed again.
    fn track_editors(&mut self, cx: &mut Context<Self>) {
        let editors = self.open_editors(cx);
        let open: HashSet<EntityId> = editors.iter().map(Entity::entity_id).collect();
        let closed: Vec<_> = (self.editors)
            .extract_if(|id, _| !open.contains(id))
            .map(|(_, (editor, _))| editor)
            .collect();
        DetachedSaves::keep(closed.into_iter(), cx);
        self.echoes.retain(|id| open.contains(id));
        for editor in &editors {
            if self.editors.contains_key(&editor.entity_id()) {
                continue;
            }
            let observed = cx.observe(editor, Self::editor_changed);
            let jumps = cx.subscribe(editor, |workbench, editor, event, cx| {
                if let EditorViewEvent::Jumped { from } = event {
                    workbench.editor_jumped(&editor, *from, cx);
                }
            });
            let subscriptions = [observed, jumps];
            (self.editors).insert(editor.entity_id(), (editor.clone(), subscriptions));
            let path = editor.read(cx).model().path().map(Path::to_owned);
            let alias = path.filter(|path| self.restored_aliases.remove(path));
            if let Some(resolved) = alias.as_deref().and_then(resolved_parents) {
                editor.update(cx, |editor, cx| {
                    editor.model_mut().move_path(resolved);
                    cx.notify();
                });
            }
            if let Some(path) = editor.read(cx).model().path().map(Path::to_owned) {
                recent_picker::record(path, false, cx);
            }
        }
        self.git.update(cx, |git, cx| git.track(&editors, cx));
        self.protect_ai_previews(cx);
        self.tint_tabs(cx);
        self.sync_ignore_files(cx);
        self.sync_problems(cx);
        self.sync_backups(cx);
        self.sync_auto_save(cx);
        // Plugins hear of buffers opened and closed, and the focus moving;
        // the editors opened paint their decorations.
        cx.defer(crate::plugin_events::sync);
        cx.defer(crate::plugin_paint::sync);
        self.sync_start_page(cx);
    }

    /// Gives the Start page to the active pane while the window has no tab
    /// open, `workbench.start_page` is on and no saved layout is still being
    /// read in, and takes it from every other pane; the pane draws it while
    /// it's empty. Coming back, it reads the recent list again.
    fn sync_start_page(&mut self, cx: &mut Context<Self>) {
        let panes = self.panes(cx);
        let empty = panes.iter().all(|pane| pane.read(cx).tabs().is_empty());
        let show = self.start_page_on && !self.restoring && empty;
        for pane in &panes {
            let page = (show && *pane == self.active).then(|| self.start_page.clone());
            pane.update(cx, |pane, cx| pane.set_start_page(page, cx));
        }
        if show && !self.start_page_shown {
            self.start_page.update(cx, |page, cx| page.reload(cx));
        }
        self.start_page_shown = show;
    }

    /// Turns the Start page on or off: `workbench.start_page`.
    pub(crate) fn set_start_page_on(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.start_page_on != on {
            self.start_page_on = on;
            self.sync_start_page(cx);
        }
    }

    /// The Start page, whether or not it shows.
    #[cfg(test)]
    pub(crate) fn start_page(&self) -> &Entity<StartPageView> {
        &self.start_page
    }

    /// Tints each open editor's tab title in its file's status colour from
    /// the Changes panel's list, and clears the tint of a file not in it.
    fn tint_tabs(&mut self, cx: &mut Context<Self>) {
        let changes = self.dock.read(cx).changes().clone();
        let tints: HashMap<PathBuf, ChangeKind> = (changes.read(cx).changed_paths())
            .map(|(path, kind)| (resolved(path), kind))
            .collect();
        for editor in self.open_editors(cx) {
            let tint = editor.read(cx).model().path().and_then(|path| {
                let kind = tints.get(&resolved(path))?;
                Some(git_panel::letter_color(*kind, cx))
            });
            editor.update(cx, |editor, cx| editor.set_tab_tint(tint, cx));
        }
    }

    pub(crate) fn open_editors(&self, cx: &App) -> Vec<Entity<EditorView>> {
        self.pane_group(cx)
            .panes()
            .into_iter()
            .flat_map(|pane| {
                (pane.read(cx).tabs().iter())
                    .filter_map(|tab| tab.editor().cloned())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Lists the problems again, and notifies every other editor sharing
    /// `editor`'s buffer, so an edit in one pane shows in the others on the
    /// next frame. Each keeps its own selections, scroll and folds.
    fn editor_changed(&mut self, editor: Entity<EditorView>, cx: &mut Context<Self>) {
        // A save, a rename or another language notifies too.
        self.sync_ignore_editor(&editor, cx);
        // A diagnostic arriving or clearing notifies, as an edit does.
        self.sync_problems(cx);
        self.sync_backups(cx);
        self.sync_auto_save(cx);
        if self.ai_changes.is_some() {
            // Text edited under a hunk can make it stale.
            self.sync_ai_changes(cx);
        } else if self.lanes.read(cx).has_work() {
            self.sync_lanes(cx);
        }
        if self.echoes.remove(&editor.entity_id()) {
            return;
        }
        let model = editor.read(cx).model();
        let sharing: Vec<_> = self
            .open_editors(cx)
            .into_iter()
            .filter(|other| *other != editor && other.read(cx).model().shares_buffer_with(model))
            .collect();
        for other in sharing {
            // Only an observed editor's notification consumes its echo.
            if self.editors.contains_key(&other.entity_id()) {
                self.echoes.insert(other.entity_id());
            }
            // Caught up now, so it reparses for the edit as it renders.
            other.update(cx, |other, cx| {
                other.model_mut().sync_display();
                cx.notify();
            });
        }
    }

    /// The active tab's editor, unless a file being read or a read error
    /// shows in its place; for a [`DiffView`], the side focused last, so
    /// the vim line, the status bar and the editor commands follow it.
    pub fn active_editor<'a>(&self, cx: &'a App) -> Option<&'a Entity<EditorView>> {
        let pane = self.active.read(cx);
        pane.active_editor().or_else(|| {
            let diff = active_diff_view(pane)?;
            let view = diff.read(cx);
            let left = !view.is_inline() && self.diff_left == Some(diff.entity_id());
            Some(if left { view.left() } else { view.right() })
        })
    }

    /// Puts `item`, new, in the pane `direction` of `pane`, or in a pane
    /// split off from `pane` that way if there's none, showing it there: the
    /// pane it's in. A pane split off is active, as a moved tab's is; one
    /// already there isn't made so.
    pub(crate) fn place_beside(
        &mut self,
        pane: &Entity<Pane>,
        direction: crate::Direction,
        item: Box<dyn kiln_shell::ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Pane> {
        use kiln_shell::PaneView as _;
        if let Some(side) = self.pane_group(cx).neighbour(pane, direction, cx) {
            side.update(cx, |side, cx| {
                side.insert_item(item, None, window, cx);
                cx.notify();
            });
            return side;
        }
        // Into `pane` unshown, then split off with it, as a tab moved is.
        let id = item.id();
        pane.update(cx, |pane, cx| {
            pane.pane_mut().push(item, cx);
            pane.items_changed(cx);
        });
        let destination = crate::pane_group::Destination::Split {
            pane: pane.clone(),
            direction,
        };
        self.workspace().clone().update(cx, |workspace, cx| {
            workspace.move_tab(pane, id, destination, window, cx)
        });
        // The pane split off, which holds it now: not found by `neighbour`,
        // which goes by where panes were last drawn.
        (self.panes(cx).into_iter())
            .find(|pane| (pane.read(cx).tabs().iter()).any(|tab| tab.item().id() == id))
            .unwrap_or_else(|| pane.clone())
    }

    /// Puts the setup wizard's sheet over the window, on its first page, with
    /// focus in it. Showing already, it stays as it is.
    pub fn show_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup.is_some() {
            return;
        }
        let workbench = cx.weak_entity();
        let setup = cx.new(|cx| SetupWizard::new(workbench, window, cx));
        window.focus(&setup.read(cx).focus_handle(), cx);
        self.setup = Some(setup);
        // Under the sheet, the Start page runs nothing.
        self.start_page.update(cx, |page, _| page.set_inert(true));
        cx.notify();
    }

    /// Whether the setup wizard's sheet shows.
    pub fn is_setup_showing(&self) -> bool {
        self.setup.is_some()
    }

    /// The sheet that shows, if it does.
    #[cfg(test)]
    pub(crate) fn setup(&self) -> Option<&Entity<SetupWizard>> {
        self.setup.as_ref()
    }

    /// Takes the sheet away, giving focus to the Start page if it shows, as on
    /// a first launch with nothing to open, else back to `previous`, what had
    /// it, or if that's gone to the active item.
    pub(crate) fn close_setup(
        &mut self,
        previous: Option<WeakFocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.setup = None;
        self.start_page.update(cx, |page, _| page.set_inert(false));
        let page =
            (self.active.read(cx).shown_start_page()).map(|page| page.read(cx).focus_handle());
        let focus = match page {
            Some(page) => page.clone(),
            None => (previous.and_then(|focus| focus.upgrade()))
                .unwrap_or_else(|| self.focus_handle(cx)),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Runs a typed command (the `workbench.*` tab commands, the `pane.*`
    /// commands, the dock's and the panels') as its action, a git command,
    /// a click on a plugin's status item, or a plugin's command, off the
    /// main thread; others go on to the app.
    fn on_run_command(&mut self, run: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        // Under the sheet, only the app's and the window's own.
        let command = run.0.command.as_str();
        if self.setup.is_some() && !command.starts_with("app.") && !command.starts_with("window.") {
            return;
        }
        // A typed command, as its action, whose handler notes it ran: the
        // tab and pane commands.
        if kiln::commands::dispatch_typed(run, window, cx) {
            return;
        }
        let editor = self.active_editor(cx).cloned();
        if crate::plugin_paint::clicked(run, editor, window, cx) {
            return;
        }
        if crate::plugin_host::dispatch(run, cx) {
            return;
        }
        #[cfg(test)]
        self.commands_run.push(run.0.clone());
        cx.propagate();
    }
}

impl Focusable for Workbench {
    /// The active editor's (a diff view's focused side), or the Markdown
    /// preview or CSV table shown in its place, or else the active viewer's, or else the
    /// pane's, so the workbench's commands apply.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if let Some(setup) = &self.setup {
            return setup.read(cx).focus_handle();
        }
        let pane = self.active.read(cx);
        match (pane.shown_preview(), self.active_editor(cx)) {
            (Some(preview), _) => preview.focus_handle(cx),
            (None, Some(editor)) => editor.focus_handle(cx),
            (None, None) => pane.focus_target(cx),
        }
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(hook) = cx.try_global::<AfterFrame>().cloned() {
            window.defer(cx, move |window, cx| (hook.0)(window, cx));
        }
        window.set_window_title(&self.active.read(cx).title(cx));
        let followed = self.follow_active_editor(window, cx);
        self.follow_lean_goals(cx);
        self.follow_undo_tree(cx);
        self.follow_sql(cx);
        self.follow_pull_requests(cx);
        self.land_problem(window, cx);
        // Once the frame says what's in view.
        if self.spelling.is_active() {
            cx.defer_in(window, |workbench, _, cx| {
                workbench.sync_spell_squiggles(cx)
            });
        }
        if self.todos.is_active() {
            cx.defer_in(window, |workbench, _, cx| workbench.sync_todo_comments(cx));
        }
        if self.embedded_shading.needs_sync() {
            cx.defer_in(window, |workbench, _, cx| {
                workbench.sync_embedded_shading(cx)
            });
        }
        let name = title_bar::window_name(self.location.as_ref(), self.root.as_deref());
        self.shell.update(cx, |shell, cx| {
            // Not from its cache in a frame that gave it another editor: a
            // notification during a draw doesn't reach this frame's cache,
            // nor ask for another frame.
            if followed {
                shell.redraw_status_bar();
            }
            // The chrome names the root, not the active item, as the
            // workspace would have it.
            if *shell.title() != name {
                shell.set_title(name, cx);
            }
            #[cfg(test)]
            shell.set_client_tiling(self.client_tiling);
        });
        // Above the status bar, or where it would be.
        let status_bar = self.status_bar_visible || self.status_bar.read(cx).line_open();
        let drop_border = fe_ui::ui_theme(cx).accent;
        let drop_wash = drop_border.opacity(0.12);
        let bottom = if status_bar { ROW_HEIGHT } else { px(0.) } + px(8.);
        let inbox_open = self.inbox.read(cx).is_open();
        // The typed commands' handlers, in the workbench's key context, flagged
        // with the plugin loads whose commands the palette lists. Not under
        // the sheet: a menu pick of one comes straight here as its action, not
        // by `on_run_command`.
        let root = match self.setup {
            Some(_) => div().key_context(KEY_CONTEXT),
            None => Self::attach_agents_commands(
                Self::attach_todo_commands(
                    Self::attach_picker_commands(Self::attach(div(), cx), cx),
                    cx,
                ),
                cx,
            ),
        };
        // With the flags of the plugin loads whose commands are listed, and
        // the debugger's (§6: the F-keys while a session is stopped).
        let debug_flags = (self.debugger(cx))
            .map(|debugger| debugger.read(cx).key_flags())
            .unwrap_or_default();
        let plugins = crate::plugin_host::key_context(cx);
        // And `remote` in a remote window (D § 10), and `ai` in a local one
        // with the AI features on, which the AI's commands' contexts need.
        let remote = self.is_remote(cx);
        let ai = self.dock.read(cx).has_ai();
        let root = match (plugins, self.setup.is_none()) {
            (plugins, true) if plugins.is_some() || !debug_flags.is_empty() || remote || ai => {
                let mut context = plugins.unwrap_or_else(|| {
                    let mut context = gpui::KeyContext::default();
                    context.add(KEY_CONTEXT);
                    context
                });
                debug_flags.iter().for_each(|flag| context.add(*flag));
                if remote {
                    context.add(crate::REMOTE_CONTEXT);
                }
                if ai {
                    context.add(crate::AI_CONTEXT);
                }
                root.key_context(context)
            }
            _ => root,
        };
        let toolbar = (self.setup.is_none())
            .then(|| crate::debug_toolbar::floating(self, cx))
            .flatten();
        root.on_action(cx.listener(Self::on_run_command))
            // Focus mode's clock: any key or mouse input is the user here.
            // Not through the workbench's own listeners: a key can be
            // dispatched from inside an update of it.
            .capture_key_down({
                let toasts = self.toasts.clone();
                move |_, _, cx| toasts.update(cx, |toasts, cx| toasts.note_input(cx))
            })
            // Only a pointer that moved: gpui sends a synthetic move after a
            // redraw, which isn't the user.
            .on_mouse_move({
                let toasts = self.toasts.clone();
                let at = std::cell::Cell::new(None);
                move |event: &gpui::MouseMoveEvent, _, cx| {
                    if at.replace(Some(event.position)) != Some(event.position) {
                        toasts.update(cx, |toasts, cx| toasts.note_input(cx));
                    }
                }
            })
            // Scrolling in the capture phase, which a child that consumes it
            // can't hide: gpui's elements have no capture handler for it.
            .child({
                let toasts = self.toasts.clone();
                gpui::canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let toasts = toasts.clone();
                        window.on_mouse_event(move |_: &gpui::ScrollWheelEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                toasts.update(cx, |toasts, cx| toasts.note_input(cx));
                            }
                        });
                    },
                )
                .absolute()
            })
            .capture_any_mouse_down({
                let toasts = self.toasts.clone();
                move |_, _, cx| toasts.update(cx, |toasts, cx| toasts.note_input(cx))
            })
            // So a modifier pressed while a panel has focus reaches the
            // editors, for their cmd-click hover.
            .on_modifiers_changed(EditorView::modifiers_changed)
            .size_full()
            // The UI family for everything in the window: the workspace, the
            // setup sheet and the toasts over it.
            .font_family(fe_gpui::ui_font_family(cx))
            .child({
                // The design's UI body text: 13/18.
                let content = div()
                    .size_full()
                    .text_size(UI_BODY.size)
                    .line_height(UI_BODY.line_height)
                    .child(self.workspace.clone());
                #[cfg(test)]
                let content = content.child({
                    let probe = self.content_text_style.clone();
                    gpui::canvas(
                        move |_, window, _| *probe.borrow_mut() = Some(window.text_style()),
                        |_, _, _, _| {},
                    )
                    .absolute()
                });
                content
            })
            .child(
                // Over the panes, so an editor's mouse-up doesn't swallow the
                // drop; without occluding, so nothing else loses the mouse.
                // A translucent wash while files are dragged over the window.
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .on_drop(cx.listener(|workbench, paths: &ExternalPaths, window, cx| {
                        workbench.drop_external(paths, window.mouse_position(), window, cx)
                    }))
                    .drag_over::<ExternalPaths>(move |style, _, _, _| {
                        style.bg(drop_wash).border_2().border_color(drop_border)
                    }),
            )
            // Over the panes, under the sheet and the toasts.
            .children(toolbar)
            .children(self.setup.clone())
            // Hidden while the inbox shows them, as its rows.
            .children((!inbox_open).then(|| {
                // Lower right inside the editor area, 12 px from its edges,
                // above the bottom panel and clear of the rail and docks, as
                // this frame lays them out (`toast::Placed`); with no panes
                // yet, or over the setup sheet (which Install's result
                // reports to), the window's own bottom right instead.
                let this = cx.weak_entity();
                let sheet = self.setup.is_some();
                let area = move |cx: &App| {
                    if sheet {
                        return None;
                    }
                    this.read_with(cx, |workbench, cx| workbench.editor_area(cx))
                        .ok()
                        .flatten()
                };
                let content = div().child(self.toasts.clone());
                #[cfg(test)]
                let content = content.child({
                    let probe = self.overlay_text_style.clone();
                    gpui::canvas(
                        move |_, window, _| *probe.borrow_mut() = Some(window.text_style()),
                        |_, _, _, _| {},
                    )
                    .absolute()
                });
                toast::Placed::new(&self.toasts, area, content, bottom, cx)
            }))
            // Above the bell, at the window's lower right.
            .children(notification_inbox_view::overlay(
                &self.inbox,
                bottom - px(4.),
                cx,
            ))
            // The window's live region, last.
            .child(fe_ui::Announcer::mount(window, cx))
    }
}

/// fastedit's own keys in the window's saved layout, beside the
/// workspace's panes ([`Workspace::on_save`]): the docks' places under
/// `docks` (`sidebar` and `terminal`, where a layout saved before the
/// workspace saved it kept them too), the sidebar's state (`dock`), the
/// terminal dock's sizes (`terminal_dock`), whether the breadcrumbs show,
/// the window's `bounds`, and its `root`: the folder it's on, which a
/// launch with no argument reopens it on (kiln-core's
/// `restore_last_quit`), whichever root's layouts it's saved among, and
/// what the run widget shows in each root (`run_tasks`).
/// A window with no root, or one that isn't UTF-8, saves none.
struct LayoutKeys {
    sidebar: Entity<Dock>,
    terminal: Entity<kiln_shell::Dock>,
    shell: Entity<Shell>,
    /// Whether the breadcrumbs show, as [`Workbench::breadcrumbs`]; or as
    /// a restored entry has them, for the workbench to follow.
    breadcrumbs: Cell<bool>,
    /// The window's bounds, as they last changed.
    bounds: Cell<Option<WindowBounds>>,
    /// While Zen Mode is on, whether the sidebar showed before it, until
    /// it's shown or hidden meanwhile.
    zen_sidebar: Cell<Option<bool>>,
    /// The workbench's root, as it last changed.
    root: std::cell::RefCell<Option<PathBuf>>,
    /// What the run widget shows in each root, a task by its label or a
    /// launch configuration by its name, as chosen or as a restored entry
    /// has it (`run_tasks`, by root).
    run_tasks:
        std::cell::RefCell<std::collections::BTreeMap<String, crate::run_widget_debug::RunChoice>>,
}

/// The active item of `pane`, if it's a diff view.
fn active_diff_view(pane: &Pane) -> Option<&Entity<DiffView>> {
    pane.pane().active_item()?.downcast_ref::<DiffView>()
}

/// The prompt shown when the open panel fails with `error`: see
/// [`kiln_platform::dialogs::open_panel_failed`].
pub(crate) fn open_panel_failed(error: &str) -> (String, String) {
    kiln_platform::dialogs::open_panel_failed(error, kiln_platform::Os::current())
}

#[cfg(test)]
thread_local! {
    /// The open panel's next answer is this error, in tests: the test
    /// platform's panel can't fail.
    pub(crate) static OPEN_PANEL_FAILS: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
}

#[path = "workbench_root.rs"]
mod workbench_root;

#[path = "workbench_files.rs"]
mod workbench_files;

#[path = "workbench_palettes.rs"]
mod workbench_palettes;

#[path = "workbench_chrome.rs"]
mod workbench_chrome;

#[path = "vim_host.rs"]
pub(crate) mod vim_host;

#[path = "git_commands.rs"]
pub(crate) mod git_commands;

#[path = "git_diff.rs"]
pub(crate) mod git_diff;

#[path = "git_stage.rs"]
mod git_stage;

#[path = "git_commit.rs"]
mod git_commit;

#[path = "git_blame.rs"]
mod git_blame;

#[path = "git_branch.rs"]
mod git_branch;

#[path = "external_drop.rs"]
mod external_drop;

#[path = "recent_picker.rs"]
pub(crate) mod recent_picker;

#[path = "picker_commands.rs"]
mod picker_commands;

#[path = "buffer_picker.rs"]
mod buffer_picker;

#[path = "git_files_picker.rs"]
mod git_files_picker;

#[path = "config_files_picker.rs"]
pub(crate) mod config_files_picker;

#[path = "keymaps_picker.rs"]
mod keymaps_picker;

#[path = "diagnostics_picker.rs"]
mod diagnostics_picker;

#[path = "buffer_lines_picker.rs"]
pub(crate) mod buffer_lines_picker;

#[path = "todo_picker.rs"]
mod todo_picker;

#[path = "todo_commands.rs"]
mod todo_commands;

#[path = "hot_exit.rs"]
pub(crate) mod hot_exit;

#[path = "toast.rs"]
pub(crate) mod toast;

#[path = "notification_inbox_view.rs"]
pub(crate) mod notification_inbox_view;

#[path = "zen_mode.rs"]
pub(crate) mod zen_mode;

#[cfg(test)]
#[path = "terminal_no_rail_tests.rs"]
mod terminal_no_rail_tests;
#[cfg(test)]
#[path = "terminal_rail_button_tests.rs"]
mod terminal_rail_button_tests;

#[cfg(test)]
#[path = "close_tests.rs"]
mod close_tests;

#[cfg(test)]
#[path = "vim_host_tests.rs"]
mod vim_host_tests;

#[cfg(test)]
#[path = "palette_tests.rs"]
mod palette_tests;

#[cfg(test)]
#[path = "layout_tests.rs"]
mod layout_tests;

#[cfg(test)]
#[path = "dock_resize_tests.rs"]
mod dock_resize_tests;

#[cfg(test)]
#[path = "dock_position_tests.rs"]
pub(crate) mod dock_position_tests;

#[cfg(test)]
#[path = "tab_git_status_tests.rs"]
mod tab_git_status_tests;

#[cfg(test)]
#[path = "windows_tests.rs"]
mod windows_tests;

#[cfg(test)]
#[path = "workspace_embed_tests.rs"]
mod workspace_embed_tests;

#[cfg(test)]
mod focus_tests {
    use std::{sync::Arc, time::Duration};

    use fe_fileview::{FileView, IndexState, LineIndex};
    use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

    use crate::{Launch, Workbench, loader::Opened};

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }

    fn focused(handle: &impl gpui::Focusable, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| handle.focus_handle(cx).is_focused(window))
    }

    /// A launch file the host opened as Large shows in a viewer that the
    /// workbench's focus handle focuses, as the app does at launch, and
    /// again once a hidden dock gives focus back: its movement keys reach
    /// it.
    #[gpui::test]
    fn a_large_launch_file_takes_the_keys(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let big = root.join("big.log");
        let text: String = (0..100).map(|row| format!("line {row:02}\n")).collect();
        std::fs::write(&big, text).unwrap();
        let view = Arc::new(FileView::open(&big).unwrap());
        let index = Arc::new(LineIndex::build(view.clone()));
        while index.progress().state == IndexState::Building {
            std::thread::sleep(Duration::from_millis(1));
        }
        let launch = Launch {
            root: Some(root),
            file: Some((big, Some(Opened::Large { view, index }))),
        };
        let (workbench, cx, _) = crate::tests::open(cx, launch);
        draw(cx);
        cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
        draw(cx);
        let viewer = workbench.read_with(cx, |workbench, cx| {
            let pane = workbench.pane().read(cx);
            pane.tabs()[pane.active().unwrap()].viewer().cloned()
        });
        let viewer = viewer.expect("the launch file shows in a viewer");
        assert!(focused(&viewer, cx));
        let head = |cx: &mut VisualTestContext| viewer.read_with(cx, |v, _| v.model().head());
        assert_eq!(head(cx), 0);
        cx.simulate_keystrokes("down");
        assert_eq!(head(cx), "line 00\n".len());

        // The project panel takes focus, then its dock hides: focus goes
        // back to the viewer.
        cx.simulate_keystrokes("cmd-shift-e");
        let panel: Entity<crate::ProjectPanel> =
            workbench.read_with(cx, |workbench: &Workbench, _| workbench.panel().clone());
        assert!(focused(&panel, cx));
        cx.simulate_keystrokes("cmd-b");
        draw(cx);
        assert!(focused(&viewer, cx));
        cx.simulate_keystrokes("down");
        assert_eq!(head(cx), 2 * "line 00\n".len());
    }
}

#[cfg(test)]
#[path = "layout_compat_tests.rs"]
mod layout_compat_tests;
