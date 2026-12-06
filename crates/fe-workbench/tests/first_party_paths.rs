//! Paths, the plugin in `extensions/plugins/paths` (T1715), as the app runs it: its checked-in
//! component, installed as a folder is, granted, and loaded by the workbench's plugin host in a
//! headless window on a workspace of its own. Completions are read from the editor's menu, hints
//! from the editor, and definitions from the language-server navigation.
//!
//! Reading the literals has native tests of its own, in the plugin's `tests/logic.rs`; they are
//! declared here too, so the workspace's test run runs them.

#[path = "../../../extensions/plugins/paths/tests/logic.rs"]
mod logic;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, atomic::AtomicBool},
    time::{Duration, Instant},
};

use fe_command::capability::{Capability, FsScope, Grants};
use fe_config::settings::LspSettings;
use fe_gpui::{EditorSettings, EditorTheme, EditorView};
use fe_lsp::{LocalLauncher, LspManager, LspNavigation};
use fe_nav::{NavRequest, NavigationProvider as _};
use fe_workbench::{
    GRANTS_FILE, Launch, PluginState, Workbench, plugin_kind, plugin_states, set_plugin_dirs,
    set_plugin_extensions,
};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::core::{
    ApiVersion,
    extension::{ExtensionApi, ExtensionSet, load_manifest},
};
use kiln_platform::config::{self as platform_config, ConfigService};
use kiln_plugin::{
    grants::GrantStore,
    manifest::{ExtensionOrigin, PluginManifest},
    paths::{Rules, to_guest, to_host_within},
};

const ID: &str = "tenmoku.paths";
/// What an install copies of the plugin's folder.
const FILES: [&str; 5] = [
    "LICENSE",
    "README.md",
    "extension.toml",
    "paths.wasm",
    "settings.schema.json",
];

static SERIAL: Mutex<()> = Mutex::new(());

/// Runs the rest of a test with no other of this binary's running, and the state directory
/// `state`.
fn serially(state: &Path) -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    // SAFETY: every test of the app takes the lock before it starts gpui.
    unsafe { std::env::set_var("TENMOKU_STATE_DIR", state) };
    for var in ["TENMOKU_CONFIG_DIR", "XDG_CONFIG_HOME"] {
        // SAFETY: as above.
        unsafe { std::env::remove_var(var) };
    }
    guard
}

/// The plugin's directory in the checkout, read when the test runs.
fn plugin_dir() -> PathBuf {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("run by cargo");
    Path::new(&manifest).join("../../extensions/plugins/paths")
}

/// The extension API this app checks manifests against.
fn api() -> ExtensionApi {
    ExtensionApi {
        app: fe_config::paths::app_id().short,
        version: ApiVersion { major: 1, minor: 1 },
        reserved: Vec::new(),
        kinds: vec![plugin_kind()],
        allowed_licenses: None,
        only_kinds: None,
    }
}

/// The capabilities the plugin's manifest asks for.
fn asked() -> Grants {
    [
        Capability::Language,
        Capability::BufferRead,
        Capability::FsRead(FsScope::Workspace),
    ]
    .into_iter()
    .collect()
}

/// `[lsp] enabled = false`.
fn no_servers() -> LspSettings {
    LspSettings {
        enabled: false,
        ..LspSettings::default()
    }
}

/// The app on a trusted workspace holding `files` (by path below it, with their contents), with `open`
/// open and focused, and the plugin installed and running. `outside` is a folder beside the
/// workspace.
struct App<'a> {
    cx: &'a mut VisualTestContext,
    workbench: Entity<Workbench>,
    root: PathBuf,
    outside: PathBuf,
    _service: gpui::Task<()>,
    _sender: platform_config::BatchSender,
    _serial: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
}

fn app<'a>(cx: &'a mut TestAppContext, files: &[(&str, &str)], open: &str) -> App<'a> {
    // Plugins run on threads of their own.
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let [state, cache, extensions, root, outside] =
        ["state", "cache", "extensions", "work", "outside"].map(|name| base.join(name));
    for dir in [&extensions, &root, &outside] {
        fs::create_dir_all(dir).unwrap();
    }
    for (path, contents) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    let serial = serially(&state);
    let user = base.join("settings.toml");
    fs::write(&user, "[extensions]\nplugins_preview = true\n").unwrap();
    let (sender, batches) = platform_config::batch_channel();
    let store = fe_config::SettingsStore::load(Some(user), None);
    let service = cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
        let service = ConfigService::new()
            .settings(store.into_inner())
            .start_with(batches, cx);
        set_plugin_dirs(cx, state.clone(), cache);
        // No language server runs: the plugin's answers are the only ones.
        fe_workbench::set_lsp_settings(cx, no_servers());
        service
    });
    cx.run_until_parked();
    let launch = Launch {
        root: Some(root.clone()),
        file: None,
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    let mut app = App {
        cx,
        workbench,
        root,
        outside,
        _service: service,
        _sender: sender,
        _serial: serial,
        _dir: dir,
    };
    // A plugin with `fs.read:workspace` reaches trusted folders only.
    app.cx.update(|_, cx| {
        (app.workbench).update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    });
    let installed = extensions.join(ID);
    fs::create_dir_all(&installed).unwrap();
    for name in FILES {
        fs::copy(plugin_dir().join(name), installed.join(name)).unwrap();
    }
    GrantStore::new(state.join(GRANTS_FILE))
        .grant(ID, (0, 1, 0), &asked(), &[], false)
        .unwrap();
    let set = ExtensionSet::discover(&extensions, &api());
    app.cx.update(|_, cx| set_plugin_extensions(cx, &set));
    app.until("the plugin to run", |app| {
        app.cx.update(|_, cx| {
            (plugin_states(cx).into_iter())
                .any(|info| info.id == ID && info.state == PluginState::Running)
        })
    });
    let pane = app
        .workbench
        .read_with(app.cx, |workbench, _| workbench.pane().clone());
    let path = app.root.join(open);
    app.cx
        .update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    app.until("the file to open", |app| {
        app.shown().is_some_and(|path| path.ends_with(open))
    });

    app
}

impl App<'_> {
    /// Runs until `done`, drawing as it goes: the plugin answers on its own thread.
    fn until(&mut self, what: &str, done: impl FnMut(&mut Self) -> bool) {
        self.until_asking(what, |_| {}, done);
    }

    /// [`until`](Self::until), running `again` after each second without it: on a loaded machine
    /// a request can pass the 100 ms the editor gives a plugin, and nothing asks again unprompted.
    fn until_asking(
        &mut self,
        what: &str,
        mut again: impl FnMut(&mut Self),
        mut done: impl FnMut(&mut Self) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut asked = Instant::now();
        loop {
            fe_test_support::draw(self.cx);
            if done(self) {
                return;
            }
            self.assert_before(deadline, what);
            if asked.elapsed() > Duration::from_secs(1) {
                again(self);
                asked = Instant::now();
            }
            self.cx.executor().advance_clock(Duration::from_millis(50));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Panics with the usual dump when `deadline` has passed.
    fn assert_before(&mut self, deadline: Instant, what: &str) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {:?}, {:?}, {:?}, {:#?}",
            self.shown(),
            self.editor().map(|_| self.text()),
            self.editor().map(|_| (self.offered(), self.hints())),
            self.cx.update(|_, cx| plugin_states(cx))
        );
    }

    fn editor(&mut self) -> Option<Entity<EditorView>> {
        self.workbench.read_with(self.cx, |workbench, cx| {
            workbench.active_editor(cx).cloned()
        })
    }

    /// The path of the file in the active editor.
    fn shown(&mut self) -> Option<PathBuf> {
        let editor = self.editor()?;
        editor.read_with(self.cx, |editor, _| {
            editor.model().path().map(Path::to_path_buf)
        })
    }

    fn text(&mut self) -> String {
        let editor = self.editor().expect("an editor");
        editor.read_with(self.cx, |editor, _| editor.model().text().to_string())
    }

    /// Puts the caret at `offset` of the active editor, and focuses it.
    fn caret(&mut self, offset: usize) {
        let editor = self.editor().expect("an editor");
        self.cx.update(|window, cx| {
            window.focus(&editor.focus_handle(cx), cx);
            editor.update(cx, |editor, cx| {
                editor.select_and_reveal(offset..offset, cx)
            });
        });
        fe_test_support::draw(self.cx);
    }

    /// The completion menu's items of files and folders: label and detail.
    fn offered(&mut self) -> BTreeMap<String, Option<String>> {
        let editor = self.editor().expect("an editor");
        editor.read_with(self.cx, |editor, _| {
            (editor.completion_matches().into_iter())
                .map(|item| (item.label.to_string(), item.detail.map(|d| d.to_string())))
                .collect()
        })
    }

    /// Waits for the menu to offer `label`, typing the last character, `last`, again to ask.
    fn until_offered(&mut self, label: &str, last: &str) -> BTreeMap<String, Option<String>> {
        self.until_asking(
            label,
            |app| {
                fe_test_support::press("backspace", app.cx);
                fe_test_support::type_text(last, app.cx);
            },
            |app| app.offered().contains_key(label),
        );
        self.offered()
    }

    /// Waits for hints that `wanted` takes, editing the text and back to ask.
    fn until_hinted(&mut self, wanted: impl Fn(&[(usize, String)]) -> bool) {
        self.until_asking(
            "the size hints",
            |app| {
                let editor = app.editor().expect("an editor");
                editor.update(app.cx, |editor, cx| {
                    let end = editor.model().text().len();
                    editor.edit_and_reveal(|_| vec![(end..end, " ".into())], cx);
                    editor.edit_and_reveal(|_| vec![(end..end + 1, "".into())], cx);
                });
            },
            |app| wanted(&app.hints()),
        );
    }

    fn hints(&mut self) -> Vec<(usize, String)> {
        let editor = self.editor().expect("an editor");
        editor.read_with(self.cx, |editor, _| editor.inlay_hints())
    }

    /// [`definitions`](Self::definitions), asked until there is one.
    fn found(&mut self, needle: &str) -> Vec<PathBuf> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let found = self.definitions(needle);
            if !found.is_empty() {
                return found;
            }
            self.assert_before(deadline, "a definition");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The files Go to Definition answers with the caret just inside the literal of the active
    /// editor that `needle` starts, relative to the root: asked as the workbench's navigation
    /// asks, through a manager of the test's own on the editor's buffer, so the plugins are its
    /// only sources. The workbench's own command can't be driven here: it waits for the answer
    /// on a background task, which a test runs on the thread the plugin's request needs.
    fn definitions(&mut self, needle: &str) -> Vec<PathBuf> {
        let offset = self.text().find(needle).expect("the literal") + 1;
        let path = self.shown().expect("a file");
        let editor = self.editor().expect("an editor");
        let (buffer, text, version, changes) = editor.update(self.cx, |editor, _| {
            let mut buffer = editor.model_mut().buffer_mut();
            let changes = buffer.subscribe();
            (
                buffer.id(),
                buffer.text().clone(),
                buffer.version(),
                changes,
            )
        });
        let mut manager = LspManager::new(Arc::new(LocalLauncher), |_| {});
        manager.update_settings(&no_servers());
        let root = Some(self.root.as_path());
        manager
            .open(
                root,
                buffer,
                text.clone(),
                version,
                changes,
                &path,
                "javascript",
            )
            .unwrap();
        let manager = Arc::new(Mutex::new(manager));
        let navigation = LspNavigation::new(Arc::downgrade(&manager), &self.root);
        let request = NavRequest {
            root: self.root.clone(),
            rel: path.strip_prefix(&self.root).unwrap().to_path_buf(),
            language: Some("javascript"),
            text,
            offset,
            buffer: Some((buffer, version)),
        };
        let asked =
            std::thread::spawn(move || navigation.definitions(&request, &AtomicBool::new(false)));
        // Serving the plugin's main-thread handoffs is all the thread does meanwhile: a draw
        // here would sit in the 100 ms the plugin's call has.
        let deadline = Instant::now() + Duration::from_secs(30);
        while !asked.is_finished() {
            self.cx.run_until_parked();
            self.assert_before(deadline, "the definitions");
            std::thread::sleep(Duration::from_millis(1));
        }
        // No source finding anything is an answer the search would be asked after.
        let found = asked.join().unwrap().map(|found| found.items);
        (found.unwrap_or_default().into_iter())
            .map(|item| item.location.rel)
            .collect()
    }
}

#[test]
fn the_manifest_asks_to_read_and_offer_only() {
    let dir = plugin_dir();
    let (manifest, diagnostics) = load_manifest(&dir, &api());
    assert_eq!(diagnostics, [], "the manifest has problems");
    let manifest = manifest.unwrap();
    assert_eq!(manifest.id, ID);
    assert_eq!(manifest.license.expr, "Apache-2.0");
    let plugin = PluginManifest::from_extension(&manifest, ExtensionOrigin::User)
        .unwrap()
        .expect("it contributes a plugin");
    assert_eq!(plugin.capabilities, asked());
    assert!(plugin.settings.is_some(), "the languages and triggers");
}

#[gpui::test]
fn first_party_paths_completes_relative_paths(cx: &mut TestAppContext) {
    let main = "const a = \"./data.txt\";\n\n";
    let mut app = app(
        cx,
        &[
            ("src/main.js", main),
            ("src/data.txt", "12345"),
            ("src/my-file.txt", ""),
            ("src/sub/one.js", ""),
            ("README.md", ""),
        ],
        "src/main.js",
    );
    // The literal that names a file shows its size.
    app.until_hinted(|hints| hints == [(main.find(';').unwrap(), "5 B".to_owned())]);

    // Typing the separator asks: the files of the file's own folder.
    app.caret(main.len() - 1);
    fe_test_support::type_text("b = \"./", app.cx);
    let offered = app.until_offered("my-file.txt", "/");
    for name in ["sub", "data.txt", "main.js"] {
        assert!(offered.contains_key(name), "no {name} in {offered:?}");
    }
    assert!(!offered.contains_key("README.md"), "{offered:?}");

    // `..` leads up, and what is typed of a name narrows the list.
    fe_test_support::type_text("../", app.cx);
    app.until_offered("README.md", "/");
    fe_test_support::type_text("REA", app.cx);
    let offered = app.until_offered("README.md", "A");
    assert!(!offered.contains_key("src"), "{offered:?}");

    // A name with punctuation before the word typed is finished, not doubled.
    fe_test_support::press("end", app.cx);
    fe_test_support::press("enter", app.cx);
    fe_test_support::press("escape", app.cx);
    let end = app.text().len();
    app.caret(end);
    fe_test_support::type_text("c = \"./", app.cx);
    app.until_offered("my-file.txt", "/");
    fe_test_support::type_text("my-fi", app.cx);
    fe_test_support::press("escape", app.cx);
    fe_test_support::press("ctrl-space", app.cx);
    app.until_offered("my-file.txt", "i");
    // Resolved, the selected item tells what the file is.
    app.until("the item's details", |app| {
        app.offered()["my-file.txt"].as_deref() == Some("File, 0 B")
    });
    fe_test_support::press("enter", app.cx);
    let text = app.text();
    assert!(text.contains("c = \"./my-file.txt"), "{text:?}");
}

#[gpui::test]
fn first_party_paths_goto_resolves_inside_root_only(cx: &mut TestAppContext) {
    let main = "a(\"../../outside/secret.txt\");\n\
                b(\"./link.txt\");\n\
                c(\"./other.js\");\n\
                d(\"./inner/../target.js\");\n";
    let mut app = app(
        cx,
        &[
            ("src/main.js", main),
            ("src/other.js", "// other\n"),
            ("src/target.js", "// the wrong one\n"),
            ("real/nested/n.js", ""),
            ("real/target.js", "// real\n"),
        ],
        "src/main.js",
    );
    let secret = app.outside.join("secret.txt");
    fs::write(&secret, "secret").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&secret, app.root.join("src/link.txt")).unwrap();
    // Only the file inside the workspace is sized, so only it was read.
    app.until_hinted(|hints| hints.len() == 1 && hints[0].1 == "9 B");
    // The file inside the root is found.
    assert_eq!(app.found("\"./other.js"), [PathBuf::from("src/other.js")]);
    // `..` through a link inside the root means what it does on disk, in the component too.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../real/nested", app.root.join("src/inner")).unwrap();
        assert_eq!(
            app.found("\"./inner/../target.js"),
            [PathBuf::from("real/target.js")]
        );
    }
    // `..` out of the root, and a link out of it, name nothing, though the file is there.
    for literal in ["\"../../outside", "\"./link.txt"] {
        assert_eq!(app.definitions(literal), Vec::<PathBuf>::new(), "{literal}");
    }
    assert_eq!(app.found("\"./other.js"), [PathBuf::from("src/other.js")]);
}

#[gpui::test]
fn first_party_paths_windows_style_paths_map_through_guest_paths(cx: &mut TestAppContext) {
    // A Windows host's file and root, as the host hands them to the plugin: the mapping is the
    // host's own, run here under its Windows rules on every OS.
    use logic::paths_core::{complete, definition};
    let host_file = r"c:\work\src\main.rs";
    let roots = [r"C:\work"];
    let file = to_guest(host_file, Rules::Windows).unwrap();
    assert_eq!(file, "/C:/work/src/main.rs");
    let files = logic::Fake(BTreeMap::from([
        ("/C:/work/src/main.rs", 1),
        ("/C:/work/src/sub/a.rs", 2),
        ("/C:/work/README.md", 3),
        ("/C:/other/secret.txt", 4),
    ]));
    // The plugin's answer to Go to Definition in `literal`, as the host takes it.
    let go = |literal: &str| {
        let text = format!("open({literal})");
        definition(&files, &file, &text, 7, "rust")
            .map(|guest| to_host_within(&guest, Rules::Windows, roots))
    };
    for (literal, host) in [
        (r#"".\\sub\\a.rs""#, r"C:\work\src\sub\a.rs"),
        (r#"r".\sub\a.rs""#, r"C:\work\src\sub\a.rs"),
        (r#""sub\\a.rs""#, r"C:\work\src\sub\a.rs"),
        (r#""..\\README.md""#, r"C:\work\README.md"),
        (r#""C:\\work\\README.md""#, r"C:\work\README.md"),
        (r#""c:/work/README.md""#, r"C:\work\README.md"),
    ] {
        // The raw string's quote is one byte further in.
        let text = format!("open({literal})");
        let offset = text.find('"').unwrap() + 1;
        let found = definition(&files, &file, &text, offset, "rust")
            .unwrap_or_else(|| panic!("nothing for {literal}"));
        assert_eq!(
            to_host_within(&found, Rules::Windows, roots).unwrap(),
            host,
            "{literal}"
        );
    }
    // A file outside the root is refused by the host, and one above the drive names nothing.
    let outside = go(r#""C:\\other\\secret.txt""#).expect("the fake reads everything");
    assert!(outside.is_err(), "{outside:?}");
    assert!(go(r#""..\\..\\..\\..\\x""#).is_none());
    let typed = r#"open(".\\sub\\"#;
    let (entries, _) = complete(&files, &file, typed, typed.len(), "rust");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, "/C:/work/src/sub/a.rs");

    // The component reads the same literals, through its own preopens.
    let main = "a(\".\\\\sub\\\\one.txt\");\n\n";
    let mut app = app(
        cx,
        &[("src/main.js", main), ("src/sub/one.txt", "1")],
        "src/main.js",
    );
    app.until_hinted(|hints| hints.len() == 1 && hints[0].1 == "1 B");
    app.caret(main.len() - 1);
    fe_test_support::type_text("b(\".\\\\sub\\\\", app.cx);
    app.until_offered("one.txt", "\\");
    assert_eq!(app.found("\".\\\\sub"), [PathBuf::from("src/sub/one.txt")]);
}
