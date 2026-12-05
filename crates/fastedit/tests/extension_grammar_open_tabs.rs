//! A tab open before its extension's grammar registers is plain text, and
//! is detected again once the grammar does: a restored tab is made at
//! launch, before the grammar has compiled.

#[allow(dead_code)]
#[path = "../src/config.rs"]
mod config;
#[allow(dead_code)]
#[path = "../src/theme.rs"]
mod theme;

use std::{
    fs,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use fe_config::SettingsStore;
use fe_gpui::{EditorSettings, EditorTheme, EditorView};
use fe_workbench::{Launch, Workbench};
use gpui::{Entity, TestAppContext, VisualTestContext};
use kiln::{
    Config,
    platform::config::{BatchSender as Sender, batch_channel},
    ui::ThemeMode,
};

/// The tests share the process-wide grammar registration, where a newer
/// batch stops an older one, so they run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

/// An extension `id` under `extensions` with one grammar of the JSON
/// fixture called `language`, its manifest's grammar table ending in
/// `keys`.
fn install(extensions: &Path, id: &str, language: &str, keys: &str) {
    let dir = extensions.join(id);
    fs::create_dir_all(&dir).unwrap();
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo");
    let fixture = Path::new(&manifest).join("../fe-syntax/tests/fixtures/tree-sitter-json.wasm");
    fs::copy(&fixture, dir.join("tree-sitter-json.wasm")).unwrap();
    fs::write(
        dir.join("extension.toml"),
        format!(
            "id = \"acme.{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
             [engine]\ntenmoku = \"1.0\"\n\n\
             [[contributes.grammars]]\nlanguage = \"{language}\"\n\
             wasm = \"tree-sitter-json.wasm\"\n{keys}\n"
        ),
    )
    .unwrap();
}

/// Waits for `name` to be registered: registering compiles on a
/// background thread.
fn registered(cx: &mut VisualTestContext, name: &str) {
    for _ in 0..600 {
        cx.run_until_parked();
        if fe_syntax::language_by_name(name).is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("{name} not registered");
}

/// A workbench over `root`, in a window of its own.
fn window(cx: &mut TestAppContext, root: &Path) -> (Entity<Workbench>, VisualTestContext) {
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let window = cx.add_window(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    let workbench = window.root(cx).unwrap();
    let cx = VisualTestContext::from_window(*window, cx);
    (workbench, cx)
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
}

/// The editor of `path`, opened in the workbench, once its language has
/// loaded: the name of that language, or `None` for plain text.
fn open(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> (Entity<EditorView>, Option<&'static str>) {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        draw(cx);
        let editor = pane.read_with(cx, |pane, _| pane.active_editor().cloned());
        if let Some(editor) = editor
            && !editor.read_with(cx, |editor, _| editor.is_loading_language())
        {
            let language = editor.read_with(cx, |editor, _| {
                editor.syntax().map(|syntax| syntax.language().name())
            });
            return (editor, language);
        }
        assert!(Instant::now() < deadline, "the file didn't open");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The app with the extensions in `state/extensions`, and the sender that
/// tells it their files changed.
fn load(cx: &mut TestAppContext, state: &Path) -> Sender {
    let user = state.join("settings.toml");
    fs::write(&user, "").unwrap();
    let (sender, batches) = batch_channel();
    let config = Config::new("dev.fastedit.test", "fastedit")
        .commands(config::register_commands)
        .settings_store(SettingsStore::load(Some(user), None).into_inner())
        .theme_mode(ThemeMode::Dark)
        .watch_with(batches);
    let config = config::with_extensions(config, state.join("extensions"));
    cx.update(|cx| kiln::init(cx, config));
    cx.run_until_parked();
    sender
}

#[gpui::test]
fn a_tab_open_before_its_grammar_registers_highlights_once_it_does(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // The project's watcher thread wakes the event loop.
    cx.executor().allow_parking();
    let state = tempfile::tempdir().unwrap();
    let extensions = state.path().join("extensions");
    fs::create_dir_all(&extensions).unwrap();
    let project = tempfile::tempdir().unwrap();
    let file = project.path().join("a.jsonx_late");
    fs::write(&file, "\"a\"\n").unwrap();
    let sender = load(cx, state.path());
    let (workbench, mut cx) = window(cx, project.path());
    let (editor, language) = open(&workbench, &file, &mut cx);
    assert_eq!(language, None);

    install(
        &extensions,
        "late",
        "jsonx_late",
        "extensions = [\"jsonx_late\"]\nhighlights = \"highlights.scm\"",
    );
    fs::write(extensions.join("late/highlights.scm"), "(string) @string\n").unwrap();
    sender.send(vec![extensions]);
    registered(&mut cx, "jsonx_late");
    let deadline = Instant::now() + Duration::from_secs(30);
    let language = loop {
        draw(&mut cx);
        let language = editor.read_with(&cx, |editor, _| {
            editor.syntax().map(|syntax| syntax.language().name())
        });
        if language.is_some() || Instant::now() >= deadline {
            break language;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(language, Some("jsonx_late"));
}
