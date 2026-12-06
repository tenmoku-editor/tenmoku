//! The harness the first-party plugin tests (`first_party_*.rs`) share: one
//! plugin installed, granted and loaded by the workbench's plugin host in a
//! headless window. What is particular to a plugin (its ids, files, grants,
//! settings and fixture) is passed in; what it reads back stays in its file.

#![allow(dead_code, unreachable_pub)]

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use fe_command::capability::Grants;
use fe_gpui::{EditorSettings, EditorTheme};
use fe_workbench::{
    GRANTS_FILE, Launch, PluginState, Workbench, plugin_kind, plugin_states, set_plugin_dirs,
    set_plugin_extensions,
};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::core::{
    ApiVersion,
    extension::{ExtensionApi, ExtensionSet},
};
use kiln_platform::config::{self as platform_config, ConfigService};
use kiln_plugin::grants::GrantStore;

static SERIAL: Mutex<()> = Mutex::new(());

/// Runs the rest of a test with no other of this binary's running, the
/// state directory `state`, and the config directory `config` (none if
/// `None`).
pub fn serially(state: &Path, config: Option<&Path>) -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    // SAFETY: every test takes the lock before it starts gpui.
    unsafe { std::env::set_var("TENMOKU_STATE_DIR", state) };
    match config {
        // SAFETY: as above.
        Some(config) => unsafe { std::env::set_var("TENMOKU_CONFIG_DIR", config) },
        None => {
            // SAFETY: as above.
            unsafe { std::env::remove_var("TENMOKU_CONFIG_DIR") };
        }
    }
    // SAFETY: as above.
    unsafe { std::env::remove_var("XDG_CONFIG_HOME") };
    guard
}

/// The plugin's directory in the checkout (`extensions/plugins/<folder>`),
/// read when the test runs.
pub fn plugin_dir(folder: &str) -> PathBuf {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("run by cargo");
    Path::new(&manifest)
        .join("../../extensions/plugins")
        .join(folder)
}

/// The extension API this app checks manifests against.
pub fn api() -> ExtensionApi {
    ExtensionApi {
        app: fe_config::paths::app_id().short,
        version: ApiVersion { major: 1, minor: 1 },
        reserved: Vec::new(),
        kinds: vec![plugin_kind()],
        allowed_licenses: None,
        only_kinds: None,
    }
}

/// Where a plugin stands, if the host has found it.
pub fn plugin_state(cx: &mut TestAppContext, id: &str) -> Option<PluginState> {
    cx.update(|cx| {
        (plugin_states(cx).into_iter())
            .find(|info| info.id == id)
            .map(|info| info.state)
    })
}

/// Runs until `done`, for at most `timeout`: plugins load, take events and
/// run jobs on their own threads.
pub fn until(
    cx: &mut TestAppContext,
    timeout: Duration,
    what: &str,
    done: impl FnMut(&mut TestAppContext) -> bool,
) {
    until_each(cx, timeout, what, done, |_| {});
}

/// [`until`], running `each` after every check that finds it not yet done
/// (to draw, or to move the test clock on).
pub fn until_each(
    cx: &mut TestAppContext,
    timeout: Duration,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
    mut each: impl FnMut(&mut TestAppContext),
) {
    let deadline = Instant::now() + timeout;
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {:#?}",
            cx.update(|cx| plugin_states(cx))
        );
        each(cx);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One plugin under test.
pub struct Plugin<'a> {
    /// Its extension id.
    pub id: &'a str,
    /// Its folder under `extensions/plugins`.
    pub folder: &'a str,
    /// The files an install copies.
    pub files: &'a [&'a str],
    /// What the install grants.
    pub grants: Grants,
}

impl Plugin<'_> {
    /// Copies the plugin's files into `extensions/<id>`.
    pub fn copy_files(&self, extensions: &Path) {
        let installed = extensions.join(self.id);
        fs::create_dir_all(&installed).unwrap();
        for name in self.files {
            fs::copy(plugin_dir(self.folder).join(name), installed.join(name)).unwrap();
        }
    }

    /// Grants what the plugin asks for, as the install prompt does on Allow.
    pub fn grant(&self, state: &Path) {
        GrantStore::new(state.join(GRANTS_FILE))
            .grant(self.id, (0, 1, 0), &self.grants, &[], false)
            .unwrap();
    }

    /// Hands the host the extensions installed in `extensions`.
    pub fn load(&self, cx: &mut TestAppContext, extensions: &Path) {
        let set = ExtensionSet::discover(extensions, &api());
        cx.update(|cx| set_plugin_extensions(cx, &set));
        cx.run_until_parked();
    }

    /// Waits, for at most `timeout`, for the plugin to run.
    pub fn until_running(&self, cx: &mut TestAppContext, timeout: Duration) {
        self.until_running_each(cx, timeout, |_| {});
    }

    /// [`until_running`](Self::until_running), running `each` after every
    /// check that finds it not yet running.
    pub fn until_running_each(
        &self,
        cx: &mut TestAppContext,
        timeout: Duration,
        each: impl FnMut(&mut TestAppContext),
    ) {
        until_each(
            cx,
            timeout,
            "the plugin to run",
            |cx| plugin_state(cx, self.id) == Some(PluginState::Running),
            each,
        );
    }

    /// Installs from the checkout's files, grants, loads, and waits for the
    /// plugin to run.
    pub fn install(
        &self,
        cx: &mut TestAppContext,
        state: &Path,
        extensions: &Path,
        timeout: Duration,
    ) {
        self.copy_files(extensions);
        self.grant(state);
        self.load(cx, extensions);
        self.until_running(cx, timeout);
    }
}

/// What an app's directories and services hold, before its window.
pub struct Env {
    /// The test's directory, dropped last.
    pub dir: tempfile::TempDir,
    pub state: PathBuf,
    pub extensions: PathBuf,
    /// The workspace, if the test has one.
    pub root: Option<PathBuf>,
    /// The folder beside it, if asked for.
    pub outside: Option<PathBuf>,
    /// The user's settings file.
    pub settings: PathBuf,
    pub service: gpui::Task<()>,
    pub sender: platform_config::BatchSender,
    pub serial: MutexGuard<'static, ()>,
}

/// How an app's directories are laid out.
#[derive(Default)]
pub struct Layout<'a> {
    /// The user's settings: `[extensions] plugins_preview = true`, then this.
    pub settings: &'a str,
    /// A workspace folder with this name, if any.
    pub root: Option<&'a str>,
    /// A folder beside the workspace with this name, if any.
    pub outside: Option<&'a str>,
    /// Keeps the settings in a config directory of their own (named
    /// `TENMOKU_CONFIG_DIR`) rather than beside the others.
    pub config: bool,
    /// Resolves symlinks in the test's directory.
    pub canonical: bool,
}

/// The settings every run of the app has: plugins on.
pub const PREVIEW: &str = "[extensions]\nplugins_preview = true\n";

/// Lays out the directories, `fixture` filling the workspace, and starts the
/// app's services, `setup` running with them.
pub fn env(
    cx: &mut TestAppContext,
    layout: &Layout,
    fixture: impl FnOnce(&Path),
    setup: impl FnOnce(&mut gpui::App),
) -> Env {
    // Plugins run on threads of their own.
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let base = if layout.canonical {
        dunce::canonicalize(dir.path()).unwrap()
    } else {
        dir.path().to_owned()
    };
    let state = base.join("state");
    let cache = base.join("cache");
    let extensions = base.join("extensions");
    let config = layout.config.then(|| base.join("config"));
    let root = layout.root.map(|name| base.join(name));
    let outside = layout.outside.map(|name| base.join(name));
    for dir in [
        Some(&extensions),
        config.as_ref(),
        root.as_ref(),
        outside.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        fs::create_dir_all(dir).unwrap();
    }
    if let Some(root) = &root {
        fixture(root);
    }
    let serial = serially(&state, config.as_deref());
    let settings = config.as_deref().unwrap_or(&base).join("settings.toml");
    fs::write(&settings, format!("{PREVIEW}{}", layout.settings)).unwrap();
    let (sender, batches) = platform_config::batch_channel();
    let store = fe_config::SettingsStore::load(Some(settings.clone()), None);
    let service = cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
        let service = ConfigService::new()
            .settings(store.into_inner())
            .start_with(batches, cx);
        set_plugin_dirs(cx, state.clone(), cache);
        setup(cx);
        service
    });
    cx.run_until_parked();
    Env {
        dir,
        state,
        extensions,
        root,
        outside,
        settings,
        service,
        sender,
        serial,
    }
}

/// A workbench on `root` in a window of its own, active and focused.
pub fn window(
    cx: &mut TestAppContext,
    root: Option<PathBuf>,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let launch = Launch { root, file: None };
    let (workbench, vcx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    vcx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    (workbench, vcx)
}
