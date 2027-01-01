//! fastedit's window shell, for any host: [`Workbench`] puts the editor
//! tabs ([`Pane`]s, split side by side or stacked in a [`PaneGroup`])
//! beside the lazy file tree on the right dock ([`ProjectPanel`]), and a
//! terminal on the bottom one ([`TerminalPanel`]).
//!
//! Its commands (`workbench.close_tab`, `workbench.next_tab`,
//! `workbench.previous_tab`, on the active pane, and the `pane.*` ones) are
//! in the [`KEY_CONTEXT`] context, registered by [`init`] and bound in
//! `fe-keymap`'s default keymap, as are the project panel's. They are
//! typed commands, `#[kiln::command]` methods on [`Workbench`] that its
//! root element handles; the few left in `fe-command` registries (the
//! search, project and Changes panels' own-context keys, the vim command
//! line's) a keystroke reaches as a [`fe_gpui::commands::RunCommand`] that
//! the panel takes. [`command_catalog`] checks them all with no app.

#[allow(
    dead_code,
    reason = "the chat panel (card AG12) routes Claude Agent chats to it"
)]
mod acp_host;
mod acp_transcript;
#[allow(
    dead_code,
    reason = "the API tool loop (card AG10) records its decisions"
)]
mod agent_audit;
#[allow(dead_code, reason = "the API tool loop (card AG10) runs the commands")]
mod agent_command;
#[allow(dead_code, reason = "the API tool loop (card AG10) runs the tools")]
mod agent_tools;
mod agents_panel;
mod ai_changes_buffers;
mod ai_changes_panel;
mod ai_features;
mod ask_picker;
mod auto_save;
pub mod bookmarks;
mod bookmarks_picker;
mod bookmarks_view;
mod build_runner;
mod build_timeline_view;
mod chat_onboarding;
mod chat_panel;
mod chat_setup;
mod chat_setup_command;
mod chat_tool_loop;
mod clipboard_picker;
mod closed_editors;
mod closing_brace_hints;
mod code_search;
mod color_literals;
mod config_problems;
pub mod coverage;
mod crash_notice;
pub mod csv_records;
mod csv_table;
mod csv_table_view;
mod databases_panel;
mod databases_store;
pub mod debug_breakpoints;
mod debug_consent;
pub mod debug_gutter;
mod debug_hover;
pub mod debug_java;
mod debug_panel;
mod debug_runs;
pub mod debug_session;
mod debug_test;
mod debug_toolbar;
mod diagnostic_owner;
mod disk_sync;
mod dock;
mod dock_focus;
mod dock_layout;
mod editor_menu;
mod embedded_shading;
mod emmet;
mod emmet_wrap;
mod encoding_picker;
mod extension_install;
mod extension_snippets;
mod extensions_picker;
pub mod external_format;
mod find_bar;
mod find_commands;
#[allow(
    dead_code,
    reason = "Compare Folders' diff tab (T2322 part 2) calls it"
)]
mod folder_compare;
mod git;
mod git_askpass;
mod git_panel;
mod github_auth;
mod go_to_line;
mod grammar_prompt;
mod harpoon;
mod help_links;
mod hierarchy_panel;
mod ignore_assist;
mod ignore_diagnostics;
mod in_place;
mod inline_edit;
mod keychain;
pub mod l10n;
mod lane_buffers;
mod lane_diff;
mod lane_marks;
mod lane_record;
mod lane_worktree;
mod lanes;
mod language_picker;
pub mod launch_defs;
mod lean_goals_panel;
mod line_ending_picker;
mod line_marks;
mod live_index;
pub mod loader;
mod log_mode;
mod lsp;
mod lsp_code_actions;
mod lsp_consent;
mod lsp_consent_prompt;
mod lsp_format;
mod lsp_rename;
pub mod memory_report;
mod name_prompt;
mod nav;
mod nav_picker;
mod notebook;
pub mod notebook_cells;
mod notebook_images;
pub mod notebook_kernel;
mod open;
mod open_at;
pub mod operations;
mod operations_status;
mod outline_panel;
mod pane;
mod pane_drag;
mod pane_group;
mod pane_toolbar;
mod path_commands;
mod peek;
mod persist;
mod picker;
mod plugin_access;
mod plugin_bridge;
mod plugin_dev;
mod plugin_diagnostics;
mod plugin_events;
mod plugin_format;
mod plugin_host;
mod plugin_log;
mod plugin_manage;
mod plugin_paint;
mod plugin_panel;
mod plugin_prompt;
mod ports_panel;
mod pre_commit_checks;
mod preserve_case;
mod process_picker;
mod project_panel;
mod pull_requests_panel;
mod query_results_view;
mod quick_open;
mod quickfix;
mod quickfix_commands;
mod quickfix_fill;
mod rainbow_variables;
mod reassigned_underline;
mod references_panel;
#[cfg(any(unix, test))]
mod remote_connect;
#[cfg(any(unix, test))]
mod remote_connect_hosts;
mod remote_pill;
#[cfg(any(unix, test))]
mod remote_ports;
mod remote_window;
mod run_consent;
pub mod run_process;
mod run_widget_debug;
pub mod runs;
mod runs_panel;
mod save_commands;
mod search_panel;
mod settings_editor;
mod setup_launch;
mod setup_wizard;
mod setup_wizard_model;
mod setup_wizard_preview;
mod shortcuts_editor;
mod snippet_picker;
pub mod spell;
mod spell_commands;
pub mod spell_ranges;
mod spell_squiggles;
mod sql_completion;
mod sql_history;
mod sql_run;
mod start_page;
mod start_page_model;
mod status_bar;
mod symbol_picker;
mod tab_index_commands;
mod tab_switcher;
mod task_commands;
pub mod task_defs;
pub mod task_problems;
mod task_run;
mod terminal_panel;
mod test_commands;
mod test_lens;
mod test_run_view;
pub mod test_runnables;
pub mod test_runner;
#[cfg(any(test, feature = "test-support"))]
// Its `pub` is for hosts, which only the feature exports it to.
#[cfg_attr(not(feature = "test-support"), allow(unreachable_pub))]
mod test_support_window;
mod theme_picker;
mod title_bar;
pub mod todo_comments;
mod toolbar_picker;
mod trust;
mod undo_tree_panel;
pub mod update_check;
mod user_snippets;
mod whats_new;
mod workbench;
mod workbench_commands;
mod workspace_edit;

use fe_command::{
    Actor, CommandId, CommandMeta, CommandTarget, ContextPredicate, Dispatched, Effect, Registry,
    Value,
};
use fe_keymap::{CatalogError, CommandCatalog};
use futures::future::{FutureExt as _, Shared};
use gpui::{App, Context, Entity, EntityId, Task, WeakEntity, Window};
use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub use ai_features::set_ai_features;
pub use crash_notice::{CrashNotice, MAX_URL, OFFERED_FOR, offer_crash_report};
pub use debug_consent::{
    DEBUG_ADAPTERS_KIND, DEBUG_CONSENT_FILE, DebugConsent, ExtensionAdapter, PendingAdapterConsent,
    adapter_files, debug_adapters_kind, decline_extension_adapter, extension_adapter_specs,
    extension_adapters, grant_extension_adapter, pending_adapter_consents, set_debug_consent_file,
    set_extension_adapters,
};
pub use dock::{Dock, DockPanel};
pub use extension_install::{InstallError, Installed, install_extension};
pub use extension_snippets::{
    ExtensionSnippet, extension_snippets, set_extension_snippets, snippet_body_error,
};
pub use git_askpass::{git_askpass_helper, set_git_askpass};
pub use git_panel::{GitPanel, GitPanelEvent};
pub use grammar_prompt::{DetectGrammar, GrammarPack};
pub use grammar_prompt::{
    FetchGrammar, GrammarInstallError, GrammarInstalled, GrammarOffer, GrammarOffers,
    InstallGrammar, PROMPT_FILE, UnknownFile, set_grammar_offers, set_unknown_file,
};
/// The plugins' grant records, for a host to read and write.
pub use kiln_plugin::grants::GrantStore;
pub use kiln_shell::MenuBarView;
pub use lsp::{extension_servers, set_lsp_settings, set_server_launcher};
pub use lsp_consent::{
    CONSENT_FILE, ExtensionConsent, ExtensionServer, Invocation, PACKAGE_MAX_FILE_BYTES,
    PACKAGE_MAX_FILES, PendingConsent, decline_extension_server, grant_extension_server,
    pending_extension_consents, set_extension_consent_file, set_extension_servers,
};
pub use open::{
    ConfigDirOverride, DocumentRoute, file_identity, open_documents, path_of_url, route_document,
    route_folder_compare, set_window_opener,
};
pub use open::{WindowFile, file_loaded, holds_only_untouched, set_file_window_opener};
pub use outline_panel::OutlinePanel;
pub use pane::{Pane, PaneEvent, Tab};
pub use pane_group::{Axis, Direction, Member, Members, PaneGroup};
pub use persist::save_toggles_to;
pub use picker::{Picker, PickerDelegate};
pub use plugin_dev::link_extension_folder;
pub use plugin_host::{
    CACHE_DIR, GRANTS_FILE, PluginDiagnostic, PluginInfo, PluginState, REBUILD, SECRETS_INDEX_FILE,
    StopReason, pending_plugin_grants, plugin_kind, plugin_states, reevaluate, set_plugin_dirs,
    set_plugin_extensions, unload_plugin,
};
pub use plugin_panel::{PanelEvent as PluginPanelEvent, PanelEvents, PluginPanel, QueuedEvent};
pub use plugin_prompt::{
    PendingPluginGrant, PluginAnswer, PluginAsk, plugin_prompt_text, show_plugin_prompt,
};
pub use ports_panel::{PortRow, PortSource};
pub use project_panel::{PANEL_WIDTH, PanelEvent, ProjectPanel};
pub use quick_open::QuickOpen;
pub use references_panel::ReferencesPanel;
#[cfg(any(unix, test))]
#[doc(hidden)]
pub use remote_connect::{set_host_files, show_connect_sheet, show_connect_under_way};
pub use remote_pill::{Pill, PillAction, PillState};
pub use remote_window::{
    ConnectStep, Dial, Dialer, attach_remote, open_remote, pill_state_of, remote_hosts,
    remote_wait_refusal, root_path, set_dialer, set_remote_window_opener, show_remote_ports,
    show_remote_state, ssh_dialer,
};
pub use search_panel::SearchPanel;
pub use setup_launch::{SetupLaunch, begin_setup, offer_setup, offer_whats_new};
pub use status_bar::{StatusBar, StatusItem, StatusSide};
pub use terminal_panel::TerminalPanel;
#[cfg(feature = "test-support")]
pub use test_support_window::registry_window;
pub use title_bar::{TITLE_BAR_HEIGHT, TRAFFIC_LIGHT_INSET, TRAFFIC_LIGHTS, titlebar_options};
pub use trust::{TrustChanged, set_trust_file};
pub use whats_new::notes_markdown as whats_new_markdown;
pub use workbench::{
    AfterFrame, AfterFrameHook, Launch, RootChanged, RootClosed, Workbench, hosts_for, local_hosts,
    resolve_launch, window_layouts,
};

use chat_panel::ChatPanel;
use hierarchy_panel::HierarchyPanel;
use workbench::git_commands::{GitCommand, GitOp, git_history::HistoryPanel, git_log::GitLogPanel};

/// The compares [`Workbench::open_compare`] opened, by their files: what
/// finds one again, whatever the window's root is now.
#[derive(Default)]
struct Compares {
    /// Each compare tab, and its files, the left first.
    open: Vec<(WeakEntity<fe_gpui::DiffView>, [PathBuf; 2])>,
    /// Each compare asked for and not yet open or failed: the workbench it
    /// opens in, its files, and what finishes once it has landed, with its
    /// view.
    pending: Vec<(EntityId, [PathBuf; 2], Opening)>,
}

/// A compare opening: done once it has landed, with its view if it opened.
type Opening = Shared<Task<Option<Entity<fe_gpui::DiffView>>>>;

impl gpui::Global for Compares {}

/// Comparing two files, from the project tree's menu (Compare with Selected,
/// Compare Selected) and `tenmoku --diff`.
impl Workbench {
    /// Opens `left`, read-only, against `right`, as `diff.compare_file`
    /// opens a file against the active one: `right` as its open buffer, else
    /// read from disk, editable, the tab titled as that command's is. A tab
    /// this opened comparing them is shown instead, and a compare of them
    /// still opening is waited for and shown if nothing was asked for,
    /// navigated to or opened meanwhile. Done once the tab is open,
    /// or the compare has failed, which a toast says. A remote window
    /// refuses, saying so: the compare reads this machine's files.
    pub fn open_compare(
        &mut self,
        left: PathBuf,
        right: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        if self.refuses_compare(cx) {
            return Task::ready(());
        }
        // Two folders: their multi-file diff.
        if left.is_dir() && right.is_dir() {
            self.open_folder_compare(left, right, window, cx);
            return Task::ready(());
        }
        if self.show_compare(&left, &right, window, cx) {
            return Task::ready(());
        }
        let me = cx.entity_id();
        let pair = [left, right];
        let compares = cx.default_global::<Compares>();
        let pending = (compares.pending.iter())
            .find(|(id, files, _)| *id == me && *files == pair)
            .map(|(_, _, landed)| landed.clone());
        if let Some(pending) = pending {
            return self.show_landed(pending, window, cx);
        }
        let op = GitOp {
            command: GitCommand::CompareFile,
            args: String::new(),
            range: None,
            editor: None,
            typed: false,
        };
        let [left, right] = pair.clone();
        let opening = self.compare_with(left, right, op, window, cx);
        let files = pair.clone();
        let landed = cx
            .spawn(async move |_, cx| {
                let diff = opening.await;
                cx.update(|cx| {
                    let compares = cx.default_global::<Compares>();
                    (compares.pending).retain(|(id, pair, _)| !(*id == me && *pair == files));
                    if let Some(diff) = &diff {
                        compares.open.retain(|(view, _)| view.upgrade().is_some());
                        compares.open.push((diff.downgrade(), files));
                    }
                });
                diff
            })
            .shared();
        (cx.default_global::<Compares>().pending).push((me, pair, landed.clone()));
        // It lands whether or not the caller waits.
        let driven = landed.clone();
        cx.spawn(async move |_, _| driven.await).detach();
        cx.spawn(async move |_, _| {
            landed.await;
        })
    }

    /// Whether a tab in this window compares `left` with `right`
    /// ([`Workbench::open_compare`]): two files, or two folders
    /// ([`Workbench::open_folder_compare`]).
    pub fn has_compare(&self, left: &Path, right: &Path, cx: &App) -> bool {
        self.compare_tab(left, right, cx).is_some()
            || self.folder_compare_tab(left, right, cx).is_some()
    }

    /// In a remote window, says a compare isn't available: whether it is.
    /// The compares read this machine's files.
    pub(crate) fn refuses_compare(&self, cx: &mut Context<Self>) -> bool {
        if !self.is_remote(cx) {
            return false;
        }
        let notice = kiln_l10n::tr!("workbench-project-compare-remote");
        workbench::toast::show(cx, workbench::toast::Toast::info(notice));
        true
    }

    /// Shows the tab comparing `left` with `right`, if there's one: whether
    /// there was.
    fn show_compare(
        &mut self,
        left: &Path,
        right: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((pane, ix)) = self.compare_tab(left, right, cx) else {
            return false;
        };
        self.activate(pane.clone(), window, cx);
        pane.update(cx, |pane, cx| pane.activate(ix, window, cx));
        true
    }

    /// The pane and index of the tab [`Workbench::open_compare`] opened
    /// comparing `left` with `right`.
    fn compare_tab(&self, left: &Path, right: &Path, cx: &App) -> Option<(Entity<Pane>, usize)> {
        let compares = cx.try_global::<Compares>()?;
        let ours = |diff: &Entity<fe_gpui::DiffView>| {
            (compares.open.iter()).any(|(view, [l, r])| {
                view.entity_id() == diff.entity_id() && l == left && r == right
            })
        };
        self.panes(cx).into_iter().find_map(|pane| {
            let ix = (pane.read(cx).tabs().iter()).position(|tab| {
                (tab.item().downcast_ref::<fe_gpui::DiffView>()).is_some_and(ours)
            })?;
            Some((pane, ix))
        })
    }
}

/// The key context the workbench's root element sets.
pub const KEY_CONTEXT: &str = "workbench";

/// The flag a remote window's root element adds to [`KEY_CONTEXT`]: the AI's
/// commands, which a remote window doesn't offer, apply only without it.
pub(crate) const REMOTE_CONTEXT: &str = "remote";

/// The flag the root element of a local window with the AI features on
/// ([`ai_features`]) adds to [`KEY_CONTEXT`]: the AI's panels' commands
/// apply only with it, so a remote window's palette and an AI-off one's
/// list none of them.
pub(crate) const AI_CONTEXT: &str = "ai";

// The crate's typed commands (`#[kiln::command]`), which `init` registers.
kiln::module!(pub(crate) fn module);

/// The global the tests that set up once (`tests/lsp.rs`,
/// `tests/lsp_quit.rs`) look for to tell whether [`init`] has run: kiln's
/// contributions, which [`module`], its first call, sets.
#[cfg(test)]
pub(crate) use kiln::Contributions as Commands;

/// Registers the workbench's commands. Call after [`fe_gpui::init`].
pub fn init(cx: &mut App) {
    // The typed commands first, registered at once whether or not
    // `kiln::init` has run: the test apps never run it.
    module(cx);
    picker::init(cx);
    plugin_panel::init(cx);
    search_panel::init(cx);
    find_commands::init(cx);
    path_commands::init(cx);
    save_commands::init(cx);
    agent_audit::init(cx);
    test_commands::init(cx);
    test_lens::init(cx);
    lane_diff::init(cx);
    github_auth::init(cx);
    pull_requests_panel::init(cx);
    lane_marks::init(cx);
    reassigned_underline::init(cx);
    csv_table::init(cx);
    csv_table_view::init(cx);
    log_mode::init(cx);
    rainbow_variables::init(cx);
    debug_breakpoints::init(cx);
    bookmarks::init(cx);
    bookmarks_view::init(cx);
    debug_session::init(cx);
    run_consent::init(cx);
    debug_runs::init(cx);
    debug_gutter::init(cx);
    debug_panel::init(cx);
    test_runner::init(cx);
    build_runner::init(cx);
    test_run_view::init(cx);
    lsp::init(cx);
    grammar_prompt::init(cx);
    language_picker::init(cx);
    editor_menu::init(cx);
    kiln_shell::menu_bar::register(cx);
    // `command_palette.toggle`, the palette listing these commands too.
    kiln_shell::command_palette::register(cx);
    // The Keyboard Shortcuts tab lists them too.
    let listed = command_list();
    cx.set_global(ListedCommands(listed.clone()));
    kiln_shell::command_palette::add_commands(cx, listed.clone());
    // A vim map's `fe:` command of any of them isn't E492.
    fe_gpui::set_host_catalog(Box::new(shared_command_catalog()));
    // And its which-key popup shows them by title.
    fe_gpui::set_host_commands(listed);
    // Saved layouts restore their editors, and their viewers of files too
    // large to edit.
    kiln_shell::layout::register_item::<fe_gpui::EditorView>(cx);
    kiln_shell::layout::register_item::<fe_gpui::FileViewer>(cx);
    // ... and their image viewers.
    kiln_shell::layout::register_item::<fe_gpui::ImageViewer>(cx);
    // ... and their PDF notices.
    kiln_shell::layout::register_item::<fe_gpui::PdfNotice>(cx);
    // ... and their hex viewers.
    kiln_shell::layout::register_item::<fe_gpui::HexViewer>(cx);
    // `app.quit` and `window.close` ask the windows' editors first.
    kiln_shell::close::init(cx);
    project_panel::init(cx);
    status_bar::init(cx);
    trust::init(cx);
    // The AI chat's view's commands, and `chat.open` from anywhere.
    fe_chat_view::init(cx);
    chat_panel::init(cx);
    chat_setup_command::init(cx);
    // The chooser in chats that can't send yet.
    chat_onboarding::init(cx);
    // The clipboard history the editor's copies, cuts and vim's register
    // writes go to, at the user's `[clipboard]` limits.
    Workbench::install_clipboard_log(cx);
    // A change to `[experimental] ai` says it applies after a restart.
    ai_features::init(cx);
    // Each window's claim on its root's lanes, and their record.
    lane_record::init(cx);
    // One buffer per file for every lane, and the editors taking it.
    lane_buffers::init(cx);
    // Instrument Sans, Spline Sans Mono and Instrument Serif (fe-fonts).
    if let Err(e) = cx.text_system().add_fonts(fe_fonts::all()) {
        log::error!("the bundled fonts weren't registered: {e:#}");
    }
    // The design's families (docs/design/design-system.md, "Type, spacing
    // and sizes"), for kiln's root, the workbench's text and the editor's
    // popovers.
    cx.set_global(fe_ui::FontFamilies {
        ui: fe_fonts::UI.into(),
        code: Some(fe_fonts::CODE.into()),
        title: fe_fonts::TITLE.into(),
    });
}

/// What a verified signed index lists of a plugin's archive: its entry
/// (`fe_registry::plugins::PluginEntry`) once the index's signature has been
/// checked (`fe_registry::plugins::verified_entry`), for
/// [`install_listed_archive`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedArchive {
    pub id: String,
    pub version: (u32, u32, u32),
    /// The archive's SHA-256, in lowercase hex.
    pub sha256: String,
    pub size: u64,
    pub entries: usize,
    /// The capabilities the entry summarises: the manifest may ask for
    /// these and no others.
    pub capabilities: Vec<String>,
}

/// Installs the archive `source`, which the signed index lists as `listed`,
/// into `extensions_dir`: the registry's verified install (T1709). The
/// listed size caps are checked first, then the archive's size and SHA-256,
/// before a byte is unpacked; then its manifest must be the listed id and
/// version and ask for no capability the listing lacks. The extension is
/// marked as installed from the registry. Reads and writes files: for a
/// background thread.
pub fn install_listed_archive(
    source: &std::path::Path,
    listed: &ListedArchive,
    extensions_dir: &std::path::Path,
) -> Result<Installed, InstallError> {
    let listed = extension_install::Listed {
        id: listed.id.clone(),
        version: listed.version,
        sha256: listed.sha256.clone(),
        size: listed.size,
        entries: listed.entries,
        capabilities: listed.capabilities.clone(),
    };
    extension_install::install_listed(source, &listed, extensions_dir)
}

/// The crates whose `#[kiln::command]`s [`command_catalog`] knows, as kiln
/// recorded them ([`kiln::recorded_catalog`]): the workbench's, and the
/// chat view's, which the default keymap binds (`chat.send`).
pub const RECORDED_COMMAND_CRATES: [&str; 2] = ["fe_workbench", "fe_chat_view"];

/// The workbench's, the editor's and the app's commands, to check keymap
/// bindings against: pass it to [`fe_keymap::KeymapStore::load`].
pub fn command_catalog() -> Box<dyn CommandCatalog> {
    #[cfg(test)]
    CATALOGS_BUILT.set(CATALOGS_BUILT.get() + 1);
    // The typed commands, with no app to have registered them, ahead of
    // the registries: the one a registry still names
    // (`project_panel.reveal_active`) is checked as typed.
    let mut catalogs: Vec<Box<dyn CommandCatalog>> = (RECORDED_COMMAND_CRATES.iter())
        .map(|krate| kiln::recorded_catalog(krate))
        .collect();
    catalogs.extend(registry_catalogs());
    Box::new(Catalog(catalogs))
}

/// [`command_catalog`], built on the first call on this thread and shared:
/// the one [`init`] hands fe-gpui, for the app's keymap to be checked
/// against too.
pub fn shared_command_catalog() -> Rc<dyn CommandCatalog> {
    thread_local! {
        static SHARED: OnceCell<Rc<dyn CommandCatalog>> = const { OnceCell::new() };
    }
    SHARED.with(|shared| shared.get_or_init(|| Rc::from(command_catalog())).clone())
}

#[cfg(test)]
std::thread_local! {
    /// How often [`command_catalog`] and [`command_list`] have built theirs
    /// on this thread.
    pub(crate) static CATALOGS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static LISTS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Every command [`command_catalog`] knows but the typed ones of
/// [`RECORDED_COMMAND_CRATES`] (which kiln's records list), each once,
/// with the title it's registered with, empty for a typed command of
/// kiln-shell's: for a reference to list them, which a catalog can't.
pub fn registry_commands() -> Vec<(CommandId, String)> {
    let mut seen = std::collections::HashSet::new();
    (registry_parts().into_iter())
        .flat_map(|part| part.commands)
        .filter(|(id, _)| seen.insert(id.to_string()))
        .collect()
}

/// The catalogs of the commands that live in registries, each once: the
/// window chrome's, the workbench's panels' own-context ones, and the
/// editor's.
fn registry_catalogs() -> Vec<Box<dyn CommandCatalog>> {
    (registry_parts().into_iter())
        .map(|part| part.catalog)
        .collect()
}

/// One of [`registry_catalogs`], with the commands it knows, so the list
/// can't miss one the catalog checks.
struct CatalogPart {
    catalog: Box<dyn CommandCatalog>,
    commands: Vec<(CommandId, String)>,
}

impl CatalogPart {
    fn registry<T: CommandTarget + 'static>(registry: Registry<T>) -> Self {
        let commands = (registry.commands())
            .map(|meta| (meta.id.clone(), meta.title.clone()))
            .collect();
        Self {
            catalog: Box::new(registry),
            commands,
        }
    }

    /// A catalog of the one typed command `A`, such as the menu bar's.
    fn typed<A: kiln_platform::command_actions::Command>(catalog: Box<dyn CommandCatalog>) -> Self {
        Self {
            catalog,
            commands: vec![(A::id(), String::new())],
        }
    }
}

fn registry_parts() -> Vec<CatalogPart> {
    let editor = fe_gpui::commands::catalog_commands();
    vec![
        CatalogPart::registry(kiln_shell::picker::registry()),
        CatalogPart::registry(search_panel::registry()),
        CatalogPart::registry(commit_box_registry()),
        CatalogPart::typed::<kiln_shell::menu_bar::Open>(kiln_shell::menu_bar::catalog()),
        CatalogPart::typed::<kiln_shell::command_palette::Toggle>(
            kiln_shell::command_palette::catalog(),
        ),
        CatalogPart::registry(project_panel::registry()),
        CatalogPart::registry(status_bar::registry()),
        CatalogPart {
            catalog: fe_gpui::commands::command_catalog(),
            commands: (editor.into_iter())
                .map(|meta| (meta.id, meta.title))
                .collect(),
        },
    ]
}

/// The commands the palette doesn't get from the typed ones: the
/// workbench's registries' and the editor's. It lists each where its
/// context holds.
pub fn command_list() -> Vec<CommandMeta> {
    #[cfg(test)]
    LISTS_BUILT.set(LISTS_BUILT.get() + 1);
    let typed = kiln::recorded_catalog("fe_workbench");
    let mut list: Vec<CommandMeta> = (search_panel::registry().commands())
        .chain(commit_box_registry().commands())
        .chain(project_panel::registry().commands())
        .chain(status_bar::registry().commands())
        // A typed command a registry still names, for its panel to pass
        // on, the palette lists as typed.
        .filter(|meta| typed.check(&meta.id, &Value::Null) == Err(CatalogError::UnknownCommand))
        .cloned()
        .collect();
    list.extend(fe_gpui::commands::command_list());
    list.extend(in_place::palette_commands());
    list
}

/// [`command_list`] as [`init`] gave it to the palette, for the Keyboard
/// Shortcuts tab to list without building the registries again.
pub(crate) struct ListedCommands(pub(crate) Vec<CommandMeta>);

impl gpui::Global for ListedCommands {}

/// The [`CommandTarget`] of the Changes panel's commit box key: nothing,
/// as the panel runs it itself.
struct CommitBoxCommands;

impl CommandTarget for CommitBoxCommands {
    type Tx = ();
    type Target<'a> = ();
}

/// The commit box's key, [`git_panel::COMMIT_COMMAND`], in the Changes
/// panel's own context: the panel takes the [`fe_gpui::commands::RunCommand`]
/// it sends, so it stays a registry command, here for the keymap and the
/// palette. The workbench's git commands are typed. Its title is its
/// `command-<id>` message, which `label()` resolves again wherever it's
/// shown.
fn commit_box_registry() -> Registry<CommitBoxCommands> {
    let mut registry = Registry::new();
    let title = kiln_l10n::message(&fe_command::l10n::command_key(git_panel::COMMIT_COMMAND));
    registry
        .register(
            git_panel::COMMIT_COMMAND,
            &title,
            |_: &mut (), _: &Actor| Ok(Dispatched::new(Effect::Notify)),
        )
        .expect("the commit box's command ID is valid")
        .context(ContextPredicate::identifier(git_panel::KEY_CONTEXT));
    registry
}

/// Each catalog in turn, until one knows the command.
struct Catalog(Vec<Box<dyn CommandCatalog>>);

impl CommandCatalog for Catalog {
    fn check(&self, command: &fe_command::CommandId, args: &Value) -> Result<(), CatalogError> {
        for catalog in &self.0 {
            match catalog.check(command, args) {
                Err(CatalogError::UnknownCommand) => {}
                result => return result,
            }
        }
        Err(CatalogError::UnknownCommand)
    }
}

#[cfg(test)]
mod ai_changes_panel_tests;
#[cfg(test)]
mod close_others_tests;
#[cfg(test)]
mod closed_editors_tests;
#[cfg(test)]
mod command_catalog_tests;
#[cfg(test)]
mod coverage_tests;
#[cfg(test)]
mod extension_snippets_tests;
#[cfg(test)]
mod external_format_tests;
#[cfg(test)]
mod external_format_wiring_tests;
#[cfg(test)]
mod grammar_prompt_tests;
#[cfg(test)]
mod list_vim_keys_tests;
#[cfg(test)]
mod lsp_consent_package_tests;
#[cfg(test)]
mod lsp_consent_relaunch_tests;
#[cfg(test)]
mod lsp_consent_tests;
#[cfg(test)]
mod middle_click_close_tests;
#[cfg(test)]
mod notebook_images_tests;
#[cfg(test)]
mod notebook_tests;
#[cfg(test)]
mod pane_pin_tests;
#[cfg(test)]
mod panel_width_tests;
#[cfg(test)]
mod path_commands_tests;
#[cfg(test)]
mod quickfix_commands_tests;
#[cfg(test)]
mod quickfix_fill_tests;
#[cfg(test)]
mod quickfix_tests;
#[cfg(test)]
mod save_commands_tests;
#[cfg(test)]
mod settings_editor_controls_tests;
#[cfg(test)]
mod settings_editor_tests;
#[cfg(test)]
mod setup_launch_tests;
#[cfg(test)]
mod setup_wizard_model_tests;
#[cfg(test)]
mod setup_wizard_preview_tests;
#[cfg(test)]
mod setup_wizard_tests;
#[cfg(test)]
mod shortcuts_editor_tests;
#[cfg(test)]
mod snippet_picker_tests;
#[cfg(test)]
mod spell_commands_tests;
#[cfg(test)]
mod spell_ranges_tests;
#[cfg(test)]
mod spell_squiggles_tests;
#[cfg(test)]
mod spell_tests;
#[cfg(test)]
mod spinner_tests;
#[cfg(test)]
mod start_page_tests;
#[cfg(test)]
mod structural_search_tests;
#[cfg(test)]
mod tab_index_commands_tests;
#[cfg(test)]
mod task_commands_tests;
#[cfg(test)]
mod task_defs_dotnet_tests;
#[cfg(test)]
mod task_defs_java_tests;
#[cfg(test)]
mod task_defs_tests;
#[cfg(test)]
mod task_problems_panel_tests;
#[cfg(test)]
mod task_problems_tests;
#[cfg(test)]
mod task_run_tests;
#[cfg(test)]
mod test_commands_tests;
#[cfg(test)]
mod test_lens_tests;
#[cfg(test)]
mod test_runnables_tests;
#[cfg(test)]
mod tests;
// Beside `tests`, whose module list is another card's to change.
#[cfg(test)]
#[path = "tests/remote_trust.rs"]
mod remote_trust_tests;
#[cfg(test)]
mod theme_tests;
#[cfg(test)]
mod todo_comments_tests;
#[cfg(test)]
mod todo_decorations_tests;
#[cfg(test)]
mod typed_command_ids_tests;
#[cfg(test)]
mod undo_persist_tests;
#[cfg(test)]
mod update_check_tests;
#[cfg(test)]
mod update_hook_tests;
#[cfg(test)]
mod user_snippets_tests;
#[cfg(test)]
mod workbench_commands_tests;
#[cfg(test)]
mod zen_mode_escape_tests;
#[cfg(test)]
mod zen_mode_tests;
