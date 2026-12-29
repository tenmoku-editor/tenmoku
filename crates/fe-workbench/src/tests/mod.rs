//! The workbench in a headless window: clicks go to the laid-out bounds of
//! the panel's rows and the pane's tabs, keys through the default keymap.
//! Fixtures are `fe_project::fixture` trees in a temporary directory.

std::thread_local! {
    /// Whether this test's remote windows take this machine's trust.
    static REMOTE_ROOTS_TRUSTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Switches this test's remote windows to this machine's trust, as a local
/// window's, so a test of what trust unlocks in one (tasks, terminal; D § 9)
/// can set `set_root_trust(true)` there. A remote window is otherwise never
/// trusted. Stands in for per-host trust until T2073 lands, which replaces
/// it. Call before opening the window; it holds for the test's thread.
pub(crate) fn trust_remote_roots_for_test() {
    REMOTE_ROOTS_TRUSTED.with(|trusted| trusted.set(true));
}

/// Whether [`trust_remote_roots_for_test`] has been called on this thread.
pub(crate) fn remote_roots_trusted_for_test() -> bool {
    REMOTE_ROOTS_TRUSTED.with(|trusted| trusted.get())
}

/// What a rooted command such as `/usr/bin/node` runs as: itself, or on
/// Windows that path on the current drive (see `fe_lsp::LoginPath::resolve`).
pub(crate) fn rooted(command: impl AsRef<std::path::Path>) -> std::path::PathBuf {
    let command = command.as_ref();
    if cfg!(windows) {
        std::path::absolute(command).unwrap()
    } else {
        command.to_owned()
    }
}

/// A program that may be run, at `path`: `text` written there, its folder
/// made, and, on Unix, its mode `0755`.
pub(crate) fn executable(path: &std::path::Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// The POSIX shell to run a test's `sh -c` scripts with: `/bin/sh`, or on
/// Windows the `sh.exe` on `PATH` (Git for Windows'), whose MSYS tools the
/// scripts use. Panics if there's none: a test that needs it can't pass.
pub(crate) fn posix_sh() -> std::path::PathBuf {
    if cfg!(windows) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .map(|dir| dir.join("sh.exe"))
            .find(|sh| sh.is_file())
            .expect("no sh.exe on PATH: these tests need Git for Windows' sh")
    } else {
        "/bin/sh".into()
    }
}

/// Whether process `pid`, as a [`posix_sh`] script's `$$` or `$!` gives it,
/// is gone: no longer there, or a zombie. On Windows those are MSYS pids, so
/// the same sh asks after it.
pub(crate) fn script_process_gone(pid: &str) -> bool {
    if cfg!(windows) {
        let kill = std::process::Command::new(posix_sh())
            .args(["-c", "kill -0 \"$1\" 2>/dev/null", "sh", pid])
            .status()
            .unwrap();
        !kill.success()
    } else {
        let ps = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&ps.stdout);
        stat.trim().is_empty() || stat.trim().starts_with('Z')
    }
}

/// Terminal settings for a shell that prints `word` (if any), then runs until
/// [`SHELL_END`] is typed: `sh` running `cat`, or on Windows `cmd`.
pub(crate) fn printing_shell(word: &str) -> fe_config::TerminalSettings {
    let (shell, args) = if cfg!(windows) {
        let mut args = vec!["/D".to_owned()];
        if !word.is_empty() {
            args.extend(["/K".to_owned(), format!("echo {word}")]);
        }
        ("cmd.exe", args)
    } else {
        let script = if word.is_empty() {
            "exec cat".to_owned()
        } else {
            format!("printf {word}; exec cat")
        };
        ("/bin/sh", vec!["-c".to_owned(), script])
    };
    fe_config::TerminalSettings {
        shell: shell.to_owned(),
        shell_args: args,
        ..fe_config::TerminalSettings::default()
    }
}

/// What ends a [`printing_shell`]: an EOF for `cat`, `exit` for `cmd`.
pub(crate) const SHELL_END: &[u8] = if cfg!(windows) { b"exit\r" } else { b"\x04" };

/// A path as a panel shows it, with `/` for the platform's separator, so
/// tests write it alike everywhere (`src/a.rs`, shown `src\a.rs` on
/// Windows).
pub(crate) fn slashed(shown: impl Into<String>) -> String {
    let shown = shown.into();
    if std::path::MAIN_SEPARATOR == '/' {
        shown
    } else {
        shown.replace(std::path::MAIN_SEPARATOR, "/")
    }
}

mod activity_rail;
mod after_frame;
#[cfg(unix)]
mod agent_command_env;
mod agent_command_tree;
mod ai_off_background;
mod ai_off_surfaces;
mod ai_off_window;
mod ai_restart_notice;
mod ask_picker;
mod bookmark_navigation;
mod bookmarks;
mod bookmarks_view;
mod bottom_panel_b3;
mod bottom_panel_groups;
mod breadcrumb_symbol_icons;
mod build_runner;
mod build_timeline_view;
mod caret_keys_hosts;
mod caret_keys_lines;
mod changes_b3;
mod chat_edit_root_spelling;
mod clipboard_picker;
mod clipboard_settings;
mod close_folder;
mod closing_brace_hints;
mod code_search;
mod coloured_icon_surfaces;
mod command_catalog_once;
mod commit_diff_b3;
mod compare_files;
mod compare_folders;
mod compare_folders_entry;
mod compare_folders_open_changes;
mod completion_as_you_type;
mod completion_words;
pub(crate) mod csv_opens_as_table;
mod csv_records;
mod csv_records_quote;
mod csv_table;
mod csv_table_editing;
mod csv_table_in_place;
mod csv_table_view;
mod databases_panel;
mod debug_attach;
mod debug_breakpoints;
mod debug_commands;
mod debug_console;
mod debug_console_refresh;
// Its adapters are stand-in shell scripts.
#[cfg(unix)]
mod debug_consent;
// As above.
#[cfg(unix)]
mod debug_consent_snapshot;
mod debug_gutter;
mod debug_hover;
mod debug_java;
mod debug_launch_operation;
mod debug_panel;
mod debug_runs;
pub(crate) mod debug_session;
mod debug_sessions;
mod debug_test;
mod debug_toolbar;
mod default_fonts;
mod default_keymaps;
mod dock_titles_locale;
mod draft_commit_message;
#[cfg(unix)]
mod draft_type_change;
mod editor_menu;
mod editor_menu_context;
mod editorconfig_clean_open;
mod embedded_shading;
mod embedded_shading_setting;
mod emmet_completion;
mod emmet_context;
mod emmet_expand;
mod emmet_tab;
mod emmet_wrap;
mod extension_replace_grants;
mod fake_github;
mod file_associations_redetect;
mod file_icon_set_surfaces;
pub(crate) mod find_bar;
mod find_bar_b3;
mod find_bar_dismiss;
mod find_keys;
mod find_regex_help;
mod find_rename;
mod git_askpass;
mod git_branch_menu;
mod git_card_markdown;
mod git_commit_box_size;
mod git_log_b3;
mod git_log_graph_width;
mod git_sync_ui;
mod github_auth;
mod gradle_custom_task;
mod grammar_file_icons;
mod grammar_prompt_html_file;
mod grammar_prompt_pp_file;
mod hex_viewer;
mod host_set;
mod hover_callers;
mod icon_theme_install;
mod inherited_trust_lsp_consent;
mod inherited_trust_run_consent;
mod language_remembered;
mod launch;
mod launch_defs;
mod lens_a11y;
mod line_marks;
mod location_title;
mod log_mode;
mod log_mode_shown;
pub(crate) mod lsp;
mod lsp_add_ons;
mod lsp_aliases;
mod lsp_aliases_language;
mod lsp_aliases_reroute;
mod lsp_colors_add_ons;
mod lsp_completion;
mod lsp_detected_venv_consent;
mod lsp_diagnostics;
mod lsp_folds_single_request;
mod lsp_fragments_locale;
mod lsp_health;
mod lsp_hover;
mod lsp_message_request;
mod lsp_message_tone;
mod lsp_nav;
mod lsp_project_command_consent;
mod lsp_quit;
mod lsp_rename_add_ons;
mod lsp_resolve_retry;
mod lsp_resolve_retry_pending;
mod lsp_status_add_ons;
mod lsp_symlinks;
mod m3_signoff;
mod memory_report;
mod menu_bar;
mod minimap_setting;
mod move_to_new_window;
mod nav;
mod nav_click;
mod nav_partial;
mod nav_pending;
mod notification_inbox_view;
mod open_folder;
mod open_settings;
mod operations;
mod operations_status;
mod outline_detail;
mod outline_kind_icons;
mod outline_panel;
mod outline_panel_followups;
mod palette_recent;
mod pane_controls_b3;
mod pane_cycle;
mod pane_drag;
mod pane_maximize;
mod pane_toolbar;
mod pane_toolbar_no_path_item;
mod pdf_notice;
mod plugin_buffer_scope;
mod plugin_edit_origin;
mod plugin_log_budget;
mod plugin_main_thread_wait;
mod ports_panel;
mod pre_commit_checks;
mod problems_ask_agent;
mod problems_b3;
mod problems_detail;
mod problems_detail_scheme;
mod process_host;
mod process_host_tools;
mod project_drag;
mod project_folder_icons;
mod project_menu;
mod project_multi_select;
mod project_new_menu;
mod project_open_to_side;
mod project_os_commands;
mod project_panel;
#[cfg(target_os = "macos")]
mod project_undo;
mod pull_request_diff;
mod pull_request_threads;
mod pull_requests_panel;
mod query_results_export;
mod query_results_view;
pub(crate) mod quick_open;
mod quick_open_races;
mod rail_b3;
mod rail_badge_placement;
mod rainbow_variables_setting;
mod reassigned_underline;
mod reassigned_underline_setting;
mod references_landing;
mod references_panel;
mod remote_connect;
mod remote_connect_cancel;
mod remote_connect_errors;
mod remote_connect_folder;
mod remote_connect_hosts;
mod remote_connect_prompt;
#[cfg(unix)]
mod remote_debug_discovery;
mod remote_debug_gap;
#[cfg(unix)]
mod remote_declared_ports;
mod remote_hang_up;
mod remote_live_log;
mod remote_no_ai;
mod remote_open_shim;
mod remote_pill;
mod remote_port_toast;
// A remote window on this machine's temporary folder, as an ssh:// URI.
#[cfg(unix)]
mod remote_lsp;
mod remote_pty_window;
mod remote_trust_not_local;
mod remote_window;
mod restore_lsp_clean;
mod restricted_mode;
mod restricted_title_bar;
mod run_consent;
mod run_process;
mod run_widget_b3;
mod run_widget_debug;
mod runs_model;
mod runs_panel;
mod search_panel;
mod search_panel_b3;
mod search_panel_cancel;
mod search_panel_followups;
mod settings_b3;
mod settings_caret;
mod sidebar_b3;
mod splits;
mod splits_followups;
mod sql_history;
mod sql_run;
mod sql_safety;
mod ssh_location;
mod ssh_sign_in;
mod status_bar;
mod status_bar_b3;
mod status_bar_go_to_line;
mod status_bar_icons;
mod symbol_icon_tints;
mod tabs;
mod task_defs_python;
mod terminal_b3;
mod terminal_plus;
mod terminal_profiles;
mod terminal_single_header;
mod test_ask_agent;
mod test_failure_detail;
mod test_lens_history;
mod test_lens_targets;
mod test_lens_untrusted;
mod test_run_view;
mod test_run_view_module_keys;
mod test_runner;
mod title_bar;
mod title_bar_b3;
mod toast_b3;
mod toast_overflow;
mod tool_window_placement;
mod tool_window_placement_followups;
mod toolbar_history;
mod trash_isolation;
mod tree_keys;
mod tree_style;
mod update_check_home;
mod user_config_hermetic;
mod vim_line;
mod vim_ls_layout;
mod vim_pick_layout;
mod vim_recording;
mod whats_new;
mod whats_new_preview;
mod window_frame;
mod window_restore;
mod workspace_edit_outside_root;
mod workspace_focus_split;

use std::{cell::Cell, path::Path, rc::Rc};

use fe_config::recent::ProjectLocation;
use fe_gpui::{EditorSettings, EditorTheme};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use kiln_shell::PanelId;

use crate::{Launch, ProjectPanel, Workbench};

/// A project's files read from the disk, as the tests read them through
/// [`crate::task_commands::TestFiles`]: `task_defs::DiskFiles` is out of
/// their reach.
pub(crate) struct Disk;

impl crate::task_defs::ProjectFiles for Disk {
    fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
        std::fs::read_to_string(path)
    }

    fn exists(&self, path: &Path) -> bool {
        path.is_file()
    }
}

/// `root` on the ssh host `neon`.
pub(crate) fn ssh(root: &Path) -> ProjectLocation {
    ssh_on("neon", root)
}

/// `root` on the ssh host `host`.
pub(crate) fn ssh_on(host: &str, root: &Path) -> ProjectLocation {
    ProjectLocation::parse(&format!("ssh://{host}{}", ssh_path(root))).unwrap()
}

pub(crate) fn ssh_path(root: &Path) -> String {
    // The path part is POSIX: on Windows `/C:/Users/...`, not `C:\Users\...`.
    let root = root.to_string_lossy().replace('\\', "/");
    if root.starts_with('/') {
        root
    } else {
        format!("/{root}")
    }
}

/// A workbench for `launch` in a headless window, run until parked, and how
/// many entries its tree had loaded right after `Workbench::new` returned.
pub(crate) fn open(
    cx: &mut TestAppContext,
    launch: Launch,
) -> (Entity<Workbench>, &mut VisualTestContext, usize) {
    open_with_hosts(cx, launch, crate::local_hosts())
}

/// [`open`], the workbench given `hosts`.
pub(crate) fn open_with_hosts(
    cx: &mut TestAppContext,
    launch: Launch,
    hosts: fe_host::HostSet,
) -> (Entity<Workbench>, &mut VisualTestContext, usize) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let loaded = Rc::new(Cell::new(usize::MAX));
    let (workbench, cx) = cx.add_window_view({
        let loaded = loaded.clone();
        move |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            let settings = EditorSettings::default();
            let mut workbench = Workbench::with_hosts(launch, hosts, theme, settings, window, cx);
            // A click on a file opens it to stay, as these tests were
            // written for; `preview_tab_tests` turns previews on.
            workbench.set_preview_tabs(false);
            let panel = workbench.panel().read(cx);
            loaded.set(panel.tree().map_or(0, |tree| tree.stats().loaded_entries));
            workbench
        }
    });
    (workbench, cx, loaded.get())
}

/// A trust file under a state directory in `state`, not made yet, with
/// `trusted` already trusted in it.
pub(crate) fn trust_file(state: &tempfile::TempDir, trusted: &[&Path]) -> std::path::PathBuf {
    let decided: Vec<_> = trusted.iter().map(|folder| (*folder, true)).collect();
    trust_file_deciding(state, &decided)
}

/// [`trust_file`], with each folder of `decided` trusted (`true`) or
/// untrusted (`false`) in it. Called again, it adds to what's there.
pub(crate) fn trust_file_deciding(
    state: &tempfile::TempDir,
    decided: &[(&Path, bool)],
) -> std::path::PathBuf {
    let file = state.path().join("state").join("trust.toml");
    let mut store = fe_config::trust::TrustStore::load(&file);
    for (folder, trusted) in decided {
        let folder = fe_config::trust::canonical(folder);
        store.set(&folder, *trusted).unwrap();
    }
    file
}

/// A new folder `name` in `dir`, by its canonical path; `/` in `name`
/// separates folders within folders.
pub(crate) fn trust_folder(dir: &tempfile::TempDir, name: &str) -> std::path::PathBuf {
    // A part at a time, so the path reads as the trust prompt shows it
    // (`\` on Windows).
    let base = fe_config::trust::canonical(dir.path());
    let path = (name.split('/')).fold(base, |path, part| path.join(part));
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// A workbench rooted at `root`.
pub(crate) fn open_root<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let (workbench, cx, _) = open(cx, launch);
    (workbench, cx)
}

/// A workbench rooted at `root`, its root trusted ([`trust`]), so git
/// reads it, and starting no language server ([`no_servers`]).
pub(crate) fn open_trusted_root<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    cx.update(no_servers);
    let (workbench, cx) = open_root(cx, root);
    trust(&workbench, cx);
    (workbench, cx)
}

/// [`open`], its root trusted ([`trust`]), so git reads it, and starting
/// no language server ([`no_servers`]).
pub(crate) fn open_trusted(
    cx: &mut TestAppContext,
    launch: Launch,
) -> (Entity<Workbench>, &mut VisualTestContext, usize) {
    cx.update(no_servers);
    let (workbench, cx, loaded) = open(cx, launch);
    trust(&workbench, cx);
    (workbench, cx, loaded)
}

/// Has the workbenches opened from now on start no language server, for a
/// test that [`trust`]s its root and needs none: in a trusted root a `.rs`,
/// `.py` or `.ts` file would start the real one, whose thread the test
/// scheduler rejects (it says it's starting even if its launch is refused).
/// Their user settings file turns `[lsp]` off, and is otherwise empty, as a
/// test's user config is, and so do the settings they start a manager with
/// (a file left open from a trusted root once another root replaced it
/// gets one of its own). Call it before the workbench opens.
pub(crate) fn no_servers(cx: &mut gpui::App) {
    static CONFIG: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        // One for every test process: written whole, then renamed into
        // place, so another process never reads it half written.
        let config = std::env::temp_dir().join("fe-workbench-tests-no-servers");
        std::fs::create_dir_all(&config).unwrap();
        let settings = config.join(fe_config::paths::SETTINGS_FILE);
        let text = "[lsp]\nenabled = false\n";
        if std::fs::read_to_string(&settings).ok().as_deref() != Some(text) {
            let written = tempfile::NamedTempFile::new_in(&config).unwrap();
            std::fs::write(written.path(), text).unwrap();
            written.persist(&settings).unwrap();
        }
        config
    });
    cx.set_global(crate::open::ConfigDirOverride(Some(config.clone())));
    let off = fe_config::settings::LspSettings {
        enabled: false,
        ..Default::default()
    };
    crate::set_lsp_settings(cx, off);
}

/// Trusts `workbench`'s root, as Trust This Folder does, then [`draw`]s,
/// so git reads it: nothing git reads or runs in a root until it's
/// trusted, and every root opens untrusted.
pub(crate) fn trust(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| trust_root(workbench, cx));
    draw(cx);
}

/// What [`trust`] does, for a test with its own app context: trusts the
/// root, which git then reads once the app runs.
pub(crate) fn trust_root(workbench: &Entity<Workbench>, cx: &mut gpui::App) {
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
}

/// Lets background work land, draws a frame, then lets what it started
/// land too (the submodules' `super::draw`).
pub(crate) use fe_test_support::draw;

/// Draws until `done` holds; panics after 30 s, naming `what`. A kernel
/// starts in well under a second, but a loaded CI runner can be slow.
pub(crate) fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    use std::{
        thread,
        time::{Duration, Instant},
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        draw(cx);
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Runs workbench command `id` as the palette would, for what has the focus,
/// then [`draw`]s.
pub(crate) fn run_command(id: &str, cx: &mut VisualTestContext) {
    run_command_in(id, &["workbench"], cx);
}

/// [`run_command`], invoked in `frames`' key contexts, outermost first (as
/// `["workbench", "editor"]`).
pub(crate) fn run_command_in(id: &str, frames: &[&str], cx: &mut VisualTestContext) {
    let frames = frames
        .iter()
        .map(|name| fe_command::ContextFrame::new(*name));
    run_command_in_frames(id, frames, cx);
}

/// Reloads `workbench`'s settings as `settings`, as a change to the
/// settings file does, from the defaults.
pub(crate) fn reload_settings(
    workbench: &Entity<Workbench>,
    settings: fe_config::Settings,
    cx: &mut VisualTestContext,
) {
    let event = fe_config::SettingsEvent {
        settings: std::sync::Arc::new(settings),
        previous: Default::default(),
        diagnostics: Vec::new(),
    };
    workbench.update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
    draw(cx);
}

/// [`run_command_in`], in `frames` as given: with their flags.
pub(crate) fn run_command_in_frames(
    id: &str,
    frames: impl IntoIterator<Item = fe_command::ContextFrame>,
    cx: &mut VisualTestContext,
) {
    let context = (frames.into_iter()).fold(fe_command::ContextStack::new(), |stack, frame| {
        stack.with(frame)
    });
    let run =
        fe_gpui::commands::RunCommand(fe_command::Invocation::of(id).unwrap().context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// Runs `git args` in `dir`, with the developer's own config shut out and a
/// fixed identity and default branch: its output, trimmed.
pub(crate) fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("run git");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?} failed: {stderr}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Opens a terminal session writing `bytes`, whose last text is `ready`
/// ([`crate::TerminalPanel::open_with_session`]), shows the terminal and
/// waits, five seconds at most, for `ready` to show: the session's view.
/// The test needs `allow_parking`. The session is a /bin/sh script.
pub(crate) fn terminal_session(
    workbench: &Entity<Workbench>,
    bytes: &str,
    ready: &str,
    cx: &mut VisualTestContext,
) -> Entity<fe_terminal_view::TerminalView> {
    let panel = workbench.read_with(cx, |workbench, _| workbench.terminal().clone());
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| panel.open_with_session(bytes, window, cx))
    });
    run_command("terminal.toggle", cx);
    let view = panel.read_with(cx, |panel, _| panel.view().unwrap().clone());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !view.read_with(cx, |view, _| {
        (view.terminal()).is_some_and(|terminal| terminal.snapshot().text().contains(ready))
    }) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the session"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        draw(cx);
    }
    draw(cx);
    view
}

/// A port nothing listens on, as far as can be known.
#[cfg(unix)]
pub(crate) fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// kiln's settings service over a user settings file in `dir` holding
/// `text`: the file's path, and the sender that reloads it (send the path
/// after rewriting the file). Call before opening a window.
pub(crate) fn settings_file(
    dir: &std::path::Path,
    text: &str,
    cx: &mut TestAppContext,
) -> (std::path::PathBuf, kiln::platform::config::BatchSender) {
    let path = dir.join(fe_config::paths::SETTINGS_FILE);
    std::fs::write(&path, text).unwrap();
    let store = fe_config::SettingsStore::load(Some(path.clone()), None);
    let (sender, batches) = kiln::platform::config::batch_channel();
    let config = kiln::Config::new("dev.fastedit.test", "fastedit")
        .settings_store(store.into_inner())
        .watch_with(batches);
    cx.update(|cx| assert_eq!(kiln::init(cx, config), []));
    cx.run_until_parked();
    (path, sender)
}

/// A repository with `files` committed, as `(path, text)`, under the real
/// temp folder, so its path is canonical, as a workbench's root is.
pub(crate) fn committed_repo(files: &[(&str, &str)]) -> tempfile::TempDir {
    let temp = dunce::canonicalize(std::env::temp_dir()).unwrap();
    let dir = tempfile::tempdir_in(temp).unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    dir
}

/// Opens `path` in `workbench`'s pane, its editor focused.
pub(crate) fn open_file(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<fe_gpui::EditorView> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let opened = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(opened, window, cx)));
    draw(cx);
    let editor = workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("a tab is shown");
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(&editor, cx), cx));
    draw(cx);
    editor
}

/// The path of the active tab's file in `workbench`'s pane, if it has one.
#[cfg(unix)]
pub(crate) fn active_path(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Option<std::path::PathBuf> {
    workbench.read_with(cx, |workbench, cx| {
        let pane = workbench.pane().read(cx);
        (pane.active_editor()).and_then(|editor| editor.read(cx).model().path().map(Into::into))
    })
}

/// The ids of the sidebar rail's buttons, top to bottom, as last drawn.
pub(crate) fn rail(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<PanelId> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).state().drawn().rail_ids()
    })
}

/// A keychain in memory that counts its reads and logs its writes, in the
/// order they're made: `set <secret>` or `delete`.
#[derive(Default)]
pub(crate) struct CountingStore {
    pub(crate) inner: kiln::core::secrets::MemoryStore,
    reads: std::sync::atomic::AtomicUsize,
    writes: std::sync::Mutex<Vec<String>>,
}

impl CountingStore {
    /// How many times it's been read.
    pub(crate) fn reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Its writes so far, first first.
    pub(crate) fn writes(&self) -> Vec<String> {
        self.writes.lock().unwrap().clone()
    }
}

impl kiln::core::secrets::SecretStore for CountingStore {
    fn get(
        &self,
        service: &str,
        account: &str,
    ) -> Result<Option<kiln::core::secrets::Secret>, kiln::core::secrets::SecretError> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.get(service, account)
    }

    fn set(
        &self,
        service: &str,
        account: &str,
        secret: &str,
    ) -> Result<(), kiln::core::secrets::SecretError> {
        self.writes.lock().unwrap().push(format!("set {secret}"));
        self.inner.set(service, account, secret)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), kiln::core::secrets::SecretError> {
        self.writes.lock().unwrap().push("delete".to_owned());
        self.inner.delete(service, account)
    }
}

/// What the window's shown toasts say, top first.
pub(crate) fn toasts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    layer.read_with(cx, |layer, _| {
        (layer.queue().shown().iter())
            .map(|entry| entry.toast.message.clone())
            .collect()
    })
}

fn panel(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<ProjectPanel> {
    workbench.read_with(cx, |workbench, _| workbench.panel().clone())
}

/// The panel's rows as `(depth, name)`.
fn rows(panel: &Entity<ProjectPanel>, cx: &mut VisualTestContext) -> Vec<(usize, String)> {
    panel.read_with(cx, |panel, _| {
        let tree = panel.tree().expect("the root is open");
        tree.rows(0..tree.row_count())
            .map(|row| (row.depth, row.name.to_string_lossy().into_owned()))
            .collect()
    })
}

/// Clicks the row named `name` where the last frame laid it out.
fn click_row(panel: &Entity<ProjectPanel>, name: &str, cx: &mut VisualTestContext) {
    click_row_with(panel, name, Modifiers::none(), cx);
}

/// [`click_row`], holding `modifiers`.
fn click_row_with(
    panel: &Entity<ProjectPanel>,
    name: &str,
    modifiers: Modifiers,
    cx: &mut VisualTestContext,
) {
    let center = row_center(panel, name, cx);
    cx.simulate_click(center, modifiers);
}

/// The centre of the row named `name`, where the last frame laid it out.
pub(crate) fn row_center(
    panel: &Entity<ProjectPanel>,
    name: &str,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    let ix = rows(panel, cx)
        .iter()
        .position(|(_, row)| row == name)
        .unwrap_or_else(|| panic!("no row {name}"));
    panel.read_with(cx, |panel, _| panel.row_bounds(ix).expect("drawn").center())
}

/// A right click at `at`, then a run of the executor.
pub(crate) fn right_click_at(at: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

/// A right click on the row named `name`, which opens its menu, then a run
/// of the executor.
pub(crate) fn right_click_row(
    panel: &Entity<ProjectPanel>,
    name: &str,
    cx: &mut VisualTestContext,
) {
    right_click_at(row_center(panel, name, cx), cx);
}

/// Clicks the open menu's item titled `title`, as drawn, then runs the
/// executor.
pub(crate) fn choose_menu_item(title: &str, cx: &mut VisualTestContext) {
    let selector: &'static str = Box::leak(format!("menu-item:{title}").into_boxed_str());
    let bounds = (cx.debug_bounds(selector)).unwrap_or_else(|| panic!("{title} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

/// A remote terminal's open request whose command has gone before it's
/// served (T2064 F6): taken off a bare session, whose server cancels it.
#[cfg(unix)]
#[gpui::test]
fn a_request_cancelled_before_it_is_served_opens_nothing(cx: &mut gpui::TestAppContext) {
    use fe_remote_proto::{
        Accept, Config, ControlOp, Mux, OpenFile, OpenFiles, PathBytes, SessionToken, chan,
    };
    use std::{os::unix::net::UnixStream, sync::Arc};

    let served = remote_window::Served::new(&[("src/main.rs", "fn main() {}\n")]);
    let opened = remote_window::app(cx);
    cx.update(|cx| served.dial(cx));
    let root = remote_window::neon(&remote_window::on_host(""));
    let (workbench, mut vcx) = remote_window::window_on(&root, cx);
    let fe_config::recent::ProjectLocation::Remote { host, .. } = &root else {
        panic!("{root} isn't remote");
    };
    let link = vcx.update(|_, cx| crate::remote_window::link_of(host, cx).unwrap());

    let (client, server) = UnixStream::pair().unwrap();
    let client = tenmoku_server::socket_link(client).unwrap();
    let server = tenmoku_server::socket_link(server).unwrap();
    let quiet = Config {
        heartbeat: None,
        ..Config::default()
    };
    let config = quiet.clone();
    let server = std::thread::spawn(move || {
        let accept = |_: &_| {
            Ok(Accept {
                session: SessionToken([7; 16]),
                streams: Vec::new(),
            })
        };
        Mux::server(server, config, accept).unwrap().0
    });
    let location = fe_remote_proto::Location {
        destination: "neon".into(),
        path: PathBytes(b"/".to_vec()),
    };
    let (mux, welcome) = Mux::client(client, quiet, location, None).unwrap();
    let server = server.join().unwrap();
    let connection = Arc::new(fe_remote_client::Connection::over(mux, welcome));

    // A folder opens a window and a file a tab, if either is opened.
    let file = |rel: &str, folder| OpenFile {
        path: PathBytes::from(remote_window::on_host(rel).as_path()),
        folder,
        line: None,
        column: None,
    };
    let asked = ControlOp::OpenFiles(OpenFiles {
        window: None,
        files: vec![file("src", true), file("src/main.rs", false)],
        wait: true,
    });
    let asked = server.request(chan::CONTROL, &asked).unwrap();
    let mut request = futures::executor::block_on(connection.next_open()).unwrap();
    asked.cancel();
    futures::executor::block_on(std::future::poll_fn(|task| request.poll_gone(task)));

    vcx.update(|_, cx| {
        crate::remote_window::serve_open(&link, Arc::downgrade(&connection), request, cx)
    });
    remote_window::draw(&mut vcx);
    assert_eq!(link.read_with(&vcx, |link, _| link.unanswered_opens()), 0);
    assert!(
        opened.borrow().is_empty(),
        "assertion: no folder window opens"
    );
    let tabs = workbench.read_with(&vcx, |workbench, cx| workbench.pane().read(cx).tabs().len());
    assert_eq!(tabs, 0, "assertion: no file opens");
}
