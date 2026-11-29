// SPDX-License-Identifier: Apache-2.0

//! A loaded plugin's key bindings in the Keyboard Shortcuts editor and in
//! Search Keymaps (T2107): its commands are listed with their titles, the
//! Source column attributes them to the plugin by its display NAME and not
//! its id, and Remove Keybinding on one writes an unbind to the user's
//! `keymap.toml` - the user outranks a host, so the unbind takes the keys
//! back.
//!
//! Like the T2106 tests these go through `kiln::init`, because the keymap
//! a plugin's layer joins is the one kiln resolves, and the Source column
//! reads the store the same resolver fills. The config directory is a
//! temporary one through `ConfigDirOverride`, so a write lands there and
//! not in the developer's.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use fe_command::{ContextFrame, ContextStack, Invocation, capability::Capability};
use fe_config::SettingsStore;
use fe_gpui::{EditorSettings, EditorTheme, commands::RunCommand};
use fe_keymap::ShortcutSource;
use gpui::{App, Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::core::{
    ApiVersion,
    extension::{ExtensionApi, load_manifest},
};
use kiln::platform::config::batch_channel;
use kiln_plugin::{
    grants::GrantStore,
    manifest::{ExtensionOrigin, PluginManifest},
};

use super::{
    Found, GRANTS_FILE, PluginHost, PluginState, plugin_kind, plugin_states, set_plugin_dirs,
    set_plugins,
};
use crate::{
    Launch, Workbench,
    open::ConfigDirOverride,
    shortcuts_editor::{MenuItem, ShortcutsEditor},
};

/// Registers `acme.tool.hello` ("Hello", `editor && !read_only`),
/// `acme.tool.spin` ("Spin", no context) and `acme.tool.invoke`.
const COMMANDS: &str = include_str!("../../../kiln/crates/kiln-plugin/tests/fixtures/commands.wat");

/// The commands fixture's plugin id.
const TOOL: &str = "acme.tool";

/// Its display name, deliberately not its id: the Source column must read
/// the name a user would recognise.
const NAME: &str = "Acme Tool";

/// The plugin's keys for `acme.tool.hello`, in `editor`.
const HELLO_KEYS: &str = "ctrl-alt-9";

/// Its keys for `acme.tool.spin`, in no context.
const SPIN_KEYS: &str = "ctrl-alt-0";

/// Keys the USER binds to one of the plugin's commands, in their own
/// `keymap.toml`. The command is the plugin's; the binding is theirs, and
/// must not be attributed to the plugin.
const USER_KEYS: &str = "ctrl-alt-5";

/// A command of the app's own, for a row that is NOT a plugin's.
///
/// Named `ui_probe` and not `probe`: gpui registers an action under its
/// last module segment, process-wide, so this cannot reuse the `probe`
/// module `plugin_bindings_tests` already has - both are compiled into
/// the one test binary and the second registration panics.
mod ui_probe {
    kiln::commands!(
        ui_probe,
        [
            /// Probe
            Probe,
        ]
    );
}

/// The app's own keys, which no plugin asks for.
const OWN_KEYS: &str = "f9";

const OPEN_SHORTCUTS: &str = "workbench.open_keyboard_shortcuts";
const SEARCH_KEYMAPS: &str = "keymaps.search";

/// A plugin's test directories, the config directory the editor writes to,
/// and the keymap batch channel kept open.
struct Plugins {
    dir: tempfile::TempDir,
    config: std::path::PathBuf,
    /// What tells the config service the keymap changed, and what keeps
    /// its watcher open.
    sender: kiln::platform::config::BatchSender,
}

impl Plugins {
    /// Plugin `acme.tool`, named [`NAME`], asking for `commands`, with
    /// `bindings` in its `[contributes.plugin]` table verbatim.
    fn install(&self, bindings: &str) -> Found {
        let dir = self.dir.path().join("extensions").join(TOOL);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("plugin.wasm"), COMMANDS).unwrap();
        fs::write(
            dir.join("extension.toml"),
            format!(
                "id = \"{TOOL}\"\nname = \"{NAME}\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
                 [engine]\ntenmoku = \"1.1\"\n\n\
                 [contributes.plugin]\nwasm = \"plugin.wasm\"\ncapabilities = [\"commands\"]\n\n\
                 {bindings}"
            ),
        )
        .unwrap();
        found(&dir)
    }

    fn grant(&self) {
        let grants = [Capability::parse("commands").unwrap()]
            .into_iter()
            .collect();
        GrantStore::new(self.dir.path().join("state").join(GRANTS_FILE))
            .grant(TOOL, (1, 0, 0), &grants, &[], false)
            .unwrap();
    }

    fn keymap(&self) -> std::path::PathBuf {
        self.config.join(fe_keymap::KEYMAP_FILE)
    }

    /// The user's keymap as it stands, or `""` if nothing wrote it.
    fn user_keymap(&self) -> String {
        fs::read_to_string(self.keymap()).unwrap_or_default()
    }
}

/// One `[[contributes.plugin.bindings]]` entry.
fn binding(keys: &str, command: &str, context: Option<&str>) -> String {
    let mut entry =
        format!("[[contributes.plugin.bindings]]\nkeys = \"{keys}\"\ncommand = \"{command}\"\n");
    if let Some(context) = context {
        entry.push_str(&format!("context = \"{context}\"\n"));
    }
    entry
}

/// The plugin in extension `dir`, as the host is handed it.
fn found(dir: &Path) -> Found {
    let api = ExtensionApi {
        app: fe_config::paths::app_id().short,
        version: ApiVersion { major: 1, minor: 1 },
        reserved: Vec::new(),
        kinds: vec![plugin_kind()],
        allowed_licenses: None,
        only_kinds: None,
    };
    let (manifest, diagnostics) = load_manifest(dir, &api);
    let manifest = manifest.unwrap_or_else(|| panic!("{diagnostics:#?}"));
    let plugin = PluginManifest::from_extension(&manifest, ExtensionOrigin::User)
        .unwrap()
        .unwrap();
    Found::new(&manifest, Ok(plugin))
}

/// The app set up through `kiln::init`, with one command of its own on
/// [`OWN_KEYS`] and the plugin host in directories of the test's.
fn start(cx: &mut TestAppContext) -> Plugins {
    // Plugins run on threads of their own.
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let config = dunce::canonicalize(dir.path()).unwrap().join("config");
    fs::create_dir_all(&config).unwrap();
    let settings = dir.path().join("settings.toml");
    fs::write(&settings, "[extensions]\nplugins_preview = true\n").unwrap();
    let (sender, batches) = batch_channel();
    let kiln_config = kiln::Config::new("dev.fastedit.test", "fastedit")
        .user_keymap(config.join(fe_keymap::KEYMAP_FILE))
        .commands(|cx| {
            fe_gpui::init(cx);
            crate::init(cx);
            ui_probe::register(cx);
            kiln::Contributions::add_commands(
                cx,
                [kiln::CommandSpec::new::<ui_probe::Probe>("Probe").keys(OWN_KEYS)],
            );
        })
        .settings_store(SettingsStore::load(Some(settings), None).into_inner())
        .theme_mode(kiln::ui::ThemeMode::Dark)
        .watch_with(batches);
    let (state_dir, cache_dir) = (dir.path().join("state"), dir.path().join("cache"));
    cx.update(|cx| {
        kiln::init(cx, kiln_config);
        set_plugin_dirs(cx, state_dir, cache_dir);
        cx.global_mut::<PluginHost>().limits.call_deadline = Duration::from_secs(30);
    });
    Plugins {
        dir,
        config,
        sender,
    }
}

/// A workbench with no folder, focused, in a window of its own, active,
/// with the config directory overridden so a keymap write lands there.
fn window<'a>(
    plugins: &Plugins,
    cx: &'a mut TestAppContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, vcx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    let config = plugins.config.clone();
    vcx.update(|window, cx| {
        cx.set_global(ConfigDirOverride(Some(config)));
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    draw(vcx);
    (workbench, vcx)
}

fn draw(vcx: &mut VisualTestContext) {
    for _ in 0..2 {
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
    }
}

/// Runs until `done`: plugins load on their own threads.
fn until(cx: &mut TestAppContext, what: &str, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        if cx.update(|cx| done(cx)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {:#?}",
            cx.update(|cx| plugin_states(cx))
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn running(cx: &App) -> bool {
    (plugin_states(cx).into_iter())
        .find(|info| info.id == TOOL)
        .map(|info| info.state)
        == Some(PluginState::Running)
}

/// Loads the plugin, bound to [`HELLO_KEYS`] and [`SPIN_KEYS`], and waits
/// for it to run.
fn load<'a>(
    plugins: &Plugins,
    cx: &'a mut TestAppContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    plugins.grant();
    let bindings = format!(
        "{}\n{}",
        binding(HELLO_KEYS, "acme.tool.hello", Some("editor")),
        binding(SPIN_KEYS, "acme.tool.spin", None)
    );
    let tool = plugins.install(&bindings);
    let (workbench, vcx) = window(plugins, cx);
    vcx.update(|_, cx| set_plugins(cx, vec![tool]));
    until(vcx, "the granted plugin to run", running);
    draw(vcx);
    (workbench, vcx)
}

/// Tells the config service the user's `keymap.toml` changed, as its
/// watcher would once a write lands: it reloads it and puts it in use.
fn reload(plugins: &Plugins, vcx: &mut VisualTestContext) {
    plugins.sender.send(vec![plugins.keymap()]);
    draw(vcx);
    let diagnostics = vcx.update(|_, cx| kiln::platform::config::diagnostics(cx).to_vec());
    assert_eq!(diagnostics, [], "the user keymap loads");
}

/// The user's keymap once an edit has landed in it: the write is queued
/// off the main thread, so this waits for the file to hold an entry.
fn wrote(plugins: &Plugins, vcx: &mut VisualTestContext) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        draw(vcx);
        let text = plugins.user_keymap();
        if text.contains("[[bindings]]") {
            return text;
        }
        assert!(Instant::now() < deadline, "nothing was written: {text:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs command `id` in the workbench's context.
fn run(id: &str, vcx: &mut VisualTestContext) {
    let context = ContextStack::new().with(ContextFrame::new("workbench"));
    let run = RunCommand(Invocation::of(id).unwrap().context(context));
    vcx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(vcx);
}

/// Opens the Keyboard Shortcuts tab and gives back its editor.
fn shortcuts(
    workbench: &Entity<Workbench>,
    vcx: &mut VisualTestContext,
) -> Entity<ShortcutsEditor> {
    run(OPEN_SHORTCUTS, vcx);
    let tabs: Vec<Entity<ShortcutsEditor>> = workbench.read_with(vcx, |workbench, cx| {
        (workbench.panes(cx).iter())
            .flat_map(|pane| {
                (pane.read(cx).tabs().iter())
                    .filter_map(|tab| tab.item().downcast::<ShortcutsEditor>())
                    .collect::<Vec<_>>()
            })
            .collect()
    });
    let [editor] = <[_; 1]>::try_from(tabs).expect("one Keyboard Shortcuts tab");
    editor
}

/// A line of the tab: command, keys, the source it reports and the text
/// its Source column shows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    command: String,
    title: String,
    keys: Option<String>,
    source: Option<ShortcutSource>,
    source_text: String,
}

fn lines(editor: &Entity<ShortcutsEditor>, vcx: &mut VisualTestContext) -> Vec<Shown> {
    editor.read_with(vcx, |editor, cx| {
        (0..editor.lines().len())
            .map(|ix| {
                let (row, binding) = editor.line(ix).unwrap();
                Shown {
                    command: row.command.clone(),
                    title: row.title.clone(),
                    keys: binding.map(|binding| binding.keys.to_string()),
                    source: binding.map(|binding| editor.source(binding)),
                    source_text: editor.source_label(row, binding, cx).to_string(),
                }
            })
            .collect()
    })
}

fn line_of(editor: &Entity<ShortcutsEditor>, command: &str, vcx: &mut VisualTestContext) -> Shown {
    let found: Vec<Shown> = (lines(editor, vcx).into_iter())
        .filter(|line| line.command == command)
        .collect();
    let [line] = <[_; 1]>::try_from(found).unwrap_or_else(|found| {
        panic!("{command} has {} lines: {found:#?}", found.len());
    });
    line
}

/// Sets the tab's search to `text`, as typing it does.
fn set_search(editor: &Entity<ShortcutsEditor>, text: &str, vcx: &mut VisualTestContext) {
    let input = editor.read_with(vcx, |editor, _| editor.search_input().clone());
    vcx.update(|window, cx| {
        input.update(cx, |input, cx| input.clear(cx));
        window.focus(&input.focus_handle(cx), cx);
    });
    vcx.simulate_input(text);
    draw(vcx);
}

/// What `keys` alone runs where focus is.
fn runs(keys: &str, vcx: &mut VisualTestContext) -> Option<String> {
    let keystroke = kiln::core::Keystroke::parse(keys).unwrap();
    vcx.update(|window, cx| {
        let stack = kiln::platform::keys::context_stack(&window.context_stack(), cx);
        kiln::platform::keys::lookup(&keystroke, &stack, cx)
            .map(|invocation| invocation.command.to_string())
    })
}

#[gpui::test]
fn shortcuts_editor_shows_the_plugin_source_and_removing_writes_an_unbind(cx: &mut TestAppContext) {
    let plugins = start(cx);
    let (workbench, vcx) = load(&plugins, cx);
    let editor = shortcuts(&workbench, vcx);

    // The plugin's commands are listed by TITLE, not by id, with the keys
    // it asked for, sourced to the plugin and attributed by its name.
    let hello = line_of(&editor, "acme.tool.hello", vcx);
    assert_eq!(hello.keys.as_deref(), Some(HELLO_KEYS));
    assert_eq!(hello.source, Some(ShortcutSource::Plugin));
    assert_eq!(hello.source_text, format!("Plugin: {NAME}"));
    assert_eq!(hello.title, "Hello");
    assert_eq!(line_of(&editor, "acme.tool.spin", vcx).title, "Spin");

    // The app's own binding is unchanged by the plugin's layer.
    let own = line_of(&editor, "ui_probe.probe", vcx);
    assert_eq!(own.source, Some(ShortcutSource::Default));
    assert_eq!(own.source_text, "Default");

    // `@source:plugin` keeps the plugin's bindings and nothing else.
    set_search(&editor, "@source:plugin", vcx);
    let found: Vec<String> = (lines(&editor, vcx).into_iter())
        .map(|line| line.command)
        .collect();
    assert_eq!(found, ["acme.tool.hello", "acme.tool.spin"]);

    // Remove Keybinding on the plugin's line writes an unbind, and the
    // keys stop running the plugin's command.
    assert_eq!(runs(SPIN_KEYS, vcx), Some("acme.tool.spin".to_owned()));
    set_search(&editor, "@source:plugin spin", vcx);
    let ix = (lines(&editor, vcx).iter())
        .position(|line| line.command == "acme.tool.spin")
        .expect("the line is found");
    vcx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.open_menu(ix, gpui::Point::default(), window, cx)
        })
    });
    let offered = editor.read_with(vcx, |editor, _| editor.menu_items().unwrap().to_vec());
    assert!(
        offered.contains(&MenuItem::RemoveKeybinding),
        "the menu offers Remove Keybinding on a plugin binding: {offered:?}"
    );
    vcx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.run_menu_item(MenuItem::RemoveKeybinding, window, cx)
        })
    });
    draw(vcx);
    // The write is queued off the main thread.
    let written = wrote(&plugins, vcx);
    assert!(written.contains(SPIN_KEYS), "{written}");
    assert!(written.contains("command = \"\""), "{written}");
    // Read back as the watcher reads it, the unbind takes the keys away:
    // the user's file is read over every host layer.
    reload(&plugins, vcx);
    assert_eq!(runs(SPIN_KEYS, vcx), None, "the unbind took the keys back");
}

#[gpui::test]
fn keymaps_picker_lists_plugin_bindings(cx: &mut TestAppContext) {
    let plugins = start(cx);
    let (workbench, vcx) = load(&plugins, cx);
    // The user binds keys of their own to the plugin's `spin`.
    fs::write(
        plugins.keymap(),
        format!("[[bindings]]\nkeys = \"{USER_KEYS}\"\ncommand = \"acme.tool.spin\"\n"),
    )
    .unwrap();
    reload(&plugins, vcx);
    run(SEARCH_KEYMAPS, vcx);
    let rows: Vec<(String, String, String, String)> = workbench.read_with(vcx, |workbench, cx| {
        let picker = (workbench.keymaps_picker(cx)).expect("the keymaps picker shows");
        picker.read(cx).delegate.sourced()
    });
    let find = |keys: &str| {
        (rows.iter().find(|row| {
            row.0
                == fe_keymap::shortcut_label(
                    &fe_keymap::KeySequence::parse_for(keys, kiln::core::Os::current()).unwrap(),
                )
        }))
        .cloned()
        .unwrap_or_else(|| panic!("no row for {keys} among {rows:#?}"))
    };
    // The plugin's binding: its command's title, its context, and the
    // plugin's name as the attribution.
    let hello = find(HELLO_KEYS);
    assert_eq!(hello.1, "Hello");
    assert_eq!(hello.2, "editor");
    assert_eq!(hello.3, format!("Plugin: {NAME}"));
    let spin = find(SPIN_KEYS);
    assert_eq!(spin.1, "Spin");
    assert_eq!(spin.2, "");
    assert_eq!(spin.3, format!("Plugin: {NAME}"));
    // The app's own binding is attributed to nobody.
    let own = find(OWN_KEYS);
    assert_eq!(own.1, "Probe");
    assert_eq!(own.3, "");
    // Nor is the user's own binding, though the command it runs IS the
    // plugin's: the column says who asked for the binding, and that was
    // the user. Only a layer a host set per owner is attributed.
    let user = find(USER_KEYS);
    assert_eq!(user.1, "Spin", "a plugin command keeps its title");
    assert_eq!(user.3, "", "the user's binding is the user's");
}
