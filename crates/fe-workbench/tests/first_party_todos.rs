//! TODOs, the plugin in `extensions/plugins/todos` (T1714), as the app runs
//! it: its checked-in component, installed in the extensions folder, granted
//! what its manifest asks for and loaded by the workbench's plugin host in a
//! headless window on a fixture project. Its scans run as real background
//! jobs, in worker stores, under the host's real limits; its rows are
//! expanded and opened by clicks on them.
//!
//! What needs no host has native tests of its own, in the plugin's
//! `tests/logic.rs`; they are declared here too, so the workspace's test run
//! runs them.

#[path = "../../../extensions/plugins/todos/tests/logic.rs"]
mod logic;

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::MutexGuard,
    time::{Duration, Instant},
};

use fe_buffer::Origin;
use fe_command::capability::{Capability, Grants};
use fe_plugin::HostState;
use fe_plugin::fastedit::editor::panels::{Host as _, Node, NodeKind, Tone, View};
use fe_plugin::panels::{MIN_UPDATE_INTERVAL, PanelViews, State};
use fe_workbench::{PluginPanel, PluginState, Workbench, plugin_states};
use gpui::{
    AnyWindowHandle, AppContext as _, Entity, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, MouseButton, TestAppContext, VisualTestContext,
};
use kiln::core::extension::load_manifest;
use kiln_platform::config as platform_config;
use kiln_plugin::{
    jobs::CANCEL_GRACE,
    manifest::{ExtensionOrigin, PluginManifest},
};
use kiln_shell::DockView as _;

/// The plugin's extension id.
const ID: &str = "tenmoku.todos";
/// The one panel it declares.
const PANEL: &str = "todos";
/// The panel's id in the dock: the plugin's id, then the panel's.
const DOCK_ID: &str = "tenmoku.todos.todos";
/// The plugin's files, as installed.
const FILES: [&str; 3] = ["extension.toml", "todos.wasm", "settings.schema.json"];

mod support;

/// The plugin's folder under `extensions/plugins`.
const FOLDER: &str = "todos";

/// The plugin under test.
fn plugin() -> support::Plugin<'static> {
    support::Plugin {
        id: ID,
        folder: FOLDER,
        files: &FILES,
        grants: asked(),
    }
}

/// The capabilities the plugin's manifest asks for.
fn asked() -> Grants {
    ["panels", "jobs", "fs.read:workspace"]
        .map(|capability| Capability::parse(capability).unwrap())
        .into_iter()
        .collect()
}

/// The app in a window on a trusted project, with the plugin running.
struct App {
    window: AnyWindowHandle,
    workbench: Entity<Workbench>,
    root: PathBuf,
    /// The user's settings file.
    settings: PathBuf,
    extensions: PathBuf,
    _service: gpui::Task<()>,
    sender: platform_config::BatchSender,
    _serial: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
}

use support::PREVIEW;

/// The app on a project `fixture` fills, the user's settings for the plugin
/// being `settings`.
fn app(cx: &mut TestAppContext, settings: &str, fixture: impl FnOnce(&Path)) -> App {
    let layout = support::Layout {
        settings,
        root: Some("project"),
        config: true,
        canonical: true,
        ..Default::default()
    };
    let env = support::env(cx, &layout, fixture, |_| {});
    let root = env.root.clone().expect("a project");
    let (workbench, vcx) = support::window(cx, Some(root.clone()));
    vcx.update(|_, cx| workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx)));
    let window = cx.windows()[0];
    let app = App {
        window,
        workbench,
        root,
        settings: env.settings,
        extensions: env.extensions,
        _service: env.service,
        sender: env.sender,
        _serial: env.serial,
        _dir: env.dir,
    };
    draw(cx, &app);
    // Installed, and granted what it asks for, as on Allow.
    plugin().install(cx, &env.state, &app.extensions, Duration::from_secs(60));
    app
}

impl App {
    /// Clicks the panel's rail button: it shows, or hides if shown.
    fn click_rail(&self, cx: &mut TestAppContext) {
        let dock = (self.workbench).read_with(cx, |workbench, _| workbench.dock().clone());
        let id = dock.read_with(cx, |dock, _| {
            (dock.state().panel_ids().into_iter())
                .find(|id| id.0 == DOCK_ID)
                .expect("the panel's rail button")
        });
        cx.update_window(self.window, |_, window, cx| {
            dock.update(cx, |dock, cx| dock.rail_clicked(id, window, cx))
        })
        .unwrap();
        draw(cx, self);
    }

    /// Opens the panel from its rail button.
    fn open(&self, cx: &mut TestAppContext) -> Entity<PluginPanel> {
        self.click_rail(cx);
        self.workbench.read_with(cx, |workbench, cx| {
            let state = workbench.dock().read(cx).state();
            state.panel::<PluginPanel>().expect("the panel")
        })
    }

    /// Clicks node `id` of the panel's view, `clicks` times, as drawn.
    fn click(&self, cx: &mut TestAppContext, id: &str, clicks: usize) {
        draw(cx, self);
        let selector: &'static str = format!("plugin-node:{id}").leak();
        let mut vcx = VisualTestContext::from_window(self.window, cx);
        let at = (vcx.debug_bounds(selector))
            .unwrap_or_else(|| panic!("node {id} isn't drawn"))
            .center();
        for click_count in 1..=clicks {
            let (button, modifiers) = (MouseButton::Left, Modifiers::none());
            vcx.simulate_event(gpui::MouseDownEvent {
                button,
                position: at,
                modifiers,
                click_count,
                first_mouse: false,
            });
            vcx.simulate_event(gpui::MouseUpEvent {
                button,
                position: at,
                modifiers,
                click_count,
            });
        }
        draw(cx, self);
    }

    /// Presses the panel's one button, from the keyboard: the panel's first
    /// tab stop.
    fn press_button(&self, cx: &mut TestAppContext, panel: &Entity<PluginPanel>) {
        draw(cx, self);
        cx.update_window(self.window, |_, window, cx| {
            window.focus(&panel.focus_handle(cx), cx)
        })
        .unwrap();
        self.press(cx, "tab enter");
    }

    /// Presses and releases each of `keys`, as the keyboard sends it: a
    /// release is what clicks a focused button.
    fn press(&self, cx: &mut TestAppContext, keys: &str) {
        for key in keys.split(' ') {
            let keystroke = Keystroke::parse(key).unwrap();
            cx.update_window(self.window, |_, window, cx| {
                let down = KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                };
                window.dispatch_event(gpui::PlatformInput::KeyDown(down), cx);
                window.dispatch_event(gpui::PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            })
            .unwrap();
            draw(cx, self);
        }
    }

    /// The active editor's file and its primary selection's text.
    fn opened(&self, cx: &mut TestAppContext) -> Option<(PathBuf, String)> {
        draw(cx, self);
        self.workbench.read_with(cx, |workbench, cx| {
            let model = workbench.active_editor(cx)?.read(cx).model();
            let range = model.primary_selection().range;
            let text = model.snapshot().text().slice_to_string(range);
            Some((model.path()?.to_owned(), text))
        })
    }

    /// Has the user's settings for the plugin be `settings`, as the settings'
    /// watcher tells of it.
    fn set_settings(&self, cx: &mut TestAppContext, settings: &str) {
        fs::write(&self.settings, format!("{PREVIEW}{settings}")).unwrap();
        self.sender.send(vec![self.settings.clone()]);
        cx.run_until_parked();
    }
}

fn draw(cx: &mut TestAppContext, app: &App) {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update_window(app.window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }
    cx.run_until_parked();
}

/// Where the plugin stands, if the host has found it.
fn state_of(cx: &mut TestAppContext) -> Option<PluginState> {
    support::plugin_state(cx, ID)
}

/// Runs until `done`: plugins load, take events and run jobs on their own
/// threads.
fn until(cx: &mut TestAppContext, what: &str, done: impl FnMut(&mut TestAppContext) -> bool) {
    support::until(cx, Duration::from_secs(60), what, done);
}

/// Waits until the panel's view is one `wanted` takes, the panel's timer
/// running: it tells the plugin whether it shows.
fn until_view(
    cx: &mut TestAppContext,
    panel: &Entity<PluginPanel>,
    what: &str,
    wanted: impl Fn(&View) -> bool,
) -> View {
    let mut last = None;
    let mut found = None;
    let deadline = Instant::now() + Duration::from_secs(60);
    while found.is_none() {
        cx.executor().advance_clock(MIN_UPDATE_INTERVAL);
        cx.run_until_parked();
        let view = panel.update(cx, |panel, cx| {
            panel.refresh(cx);
            panel.view().cloned()
        });
        found = view.clone().filter(|view| wanted(view));
        last = view.or(last);
        if found.is_none() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {:#?}\n{:#?}",
                last.map(|view| (status(&view), rows(&view))),
                cx.update(|cx| plugin_states(cx))
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    found.expect("found above")
}

fn node<'a>(view: &'a View, id: &str) -> Option<&'a Node> {
    view.nodes.iter().find(|node| node.id == id)
}

fn status(view: &View) -> String {
    match &node(view, "status").expect("the bar").kind {
        NodeKind::Text(text) => text.text.clone(),
        other => panic!("{other:?}"),
    }
}

/// Whether no scan is under way.
fn idle(view: &View) -> bool {
    node(view, "cancel").is_none()
}

/// The tree's rows as `(label, detail)`, a file's items under it indented.
fn rows(view: &View) -> Vec<(String, String)> {
    let Some(list) = node(view, "results") else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    let mut add = |index: u32, indent: &str| {
        let node = &view.nodes[index as usize];
        let NodeKind::TreeItem(item) = &node.kind else {
            panic!("{node:?}");
        };
        let detail = item.detail.clone().unwrap_or_default();
        rows.push((format!("{indent}{}", item.label), detail));
        node.children.clone()
    };
    for &file in &list.children {
        for item in add(file, "") {
            add(item, "  ");
        }
    }
    rows
}

/// The rows of `rows`, for comparing with [`rows`].
fn texts(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    (rows.iter())
        .map(|(label, detail)| ((*label).to_owned(), (*detail).to_owned()))
        .collect()
}

/// The id of the row labelled `label`.
fn row_id(view: &View, label: &str) -> String {
    (view.nodes.iter())
        .find(|node| matches!(&node.kind, NodeKind::TreeItem(item) if item.label == label))
        .unwrap_or_else(|| panic!("no row {label:?}: {:#?}", rows(view)))
        .id
        .clone()
}

/// Checks `view` as the host checks every view a plugin sets.
fn assert_valid(view: &View) {
    let grants = asked();
    let mut store = HostState {
        panels: State::new(ID, &grants, &[PANEL.to_owned()], &PanelViews::new()),
        ..HostState::default()
    };
    store
        .set_view(PANEL.into(), view.clone())
        .unwrap_or_else(|error| panic!("the view is refused: {error:?}"));
}

fn write(root: &Path, path: &str, contents: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// A small project: items in three files, and what isn't listed.
fn project(root: &Path) {
    write(
        root,
        "src/main.rs",
        "fn main() {\n    // é TODO: write it\n    /* FIXME(ana): broken */\n}\n",
    );
    write(
        root,
        "src/lib.rs",
        "//! HACK: hold it together\r\n// TODOS\r\n",
    );
    write(
        root,
        "notes.txt",
        "\u{feff}TODO: first\nnothing\nMINE: not a default\n",
    );
    write(root, "docs/plain.md", "no items\n");
    // Left out: by the default globs, as data, as too big, and as a link.
    write(root, "target/debug/out.rs", "// TODO: built\n");
    write(root, ".git/description", "TODO: git's\n");
    write(root, "a/node_modules/x.js", "// TODO: theirs\n");
    write(root, "data.bin", b"TODO: data\0\n");
    write(root, "big.txt", "TODO: big\n".repeat(300_000));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("src", root.join("link")).unwrap();
        std::os::unix::fs::symlink("notes.txt", root.join("link.txt")).unwrap();
    }
}

#[test]
fn first_party_todos_asks_for_panels_jobs_and_reading_the_workspace_only() {
    let dir = support::plugin_dir(FOLDER);
    let (manifest, diagnostics) = load_manifest(&dir, &support::api());
    assert_eq!(diagnostics, [], "the manifest has problems");
    let manifest = manifest.unwrap();
    assert_eq!(
        (manifest.id.as_str(), manifest.license.expr.as_str()),
        (ID, "Apache-2.0")
    );
    let plugin = PluginManifest::from_extension(&manifest, ExtensionOrigin::User)
        .unwrap()
        .expect("it contributes a plugin");
    assert_eq!(plugin.capabilities, asked());
    let panels: Vec<_> = (plugin.panels.iter())
        .map(|panel| (panel.id.as_str(), panel.tick_ms, panel.keys))
        .collect();
    assert_eq!(panels, [(PANEL, None, false)]);
    let schema = plugin.settings.expect("it contributes settings");
    let keys: Vec<&str> = schema.keys.keys().map(String::as_str).collect();
    assert_eq!(keys, ["exclude", "keywords"]);

    // The default keywords are the ones the editor's own badges know, which
    // its keywords' Debug form lists.
    let known = format!("{:?}", fe_workbench::todo_comments::Keywords::default());
    let known: BTreeSet<String> = (known.split('"').skip(1).step_by(2))
        .map(str::to_owned)
        .collect();
    let default = schema.keys["keywords"].default.clone().unwrap();
    let ours: BTreeSet<String> = (default.as_array().unwrap().iter())
        .map(|word| word.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ours, known);
}

#[gpui::test]
fn first_party_todos_scans_a_fixture_workspace(cx: &mut TestAppContext) {
    let app = app(cx, "", project);
    let panel = app.open(cx);
    let view = until_view(cx, &panel, "the scan", |view| {
        idle(view) && node(view, "results").is_some()
    });
    assert_valid(&view);
    assert_eq!(status(&view), "4 TODOs in 3 files.");
    // Files in path order, their items not in the tree until expanded.
    let files = [
        ("notes.txt", "1 item"),
        ("src/lib.rs", "1 item"),
        ("src/main.rs", "2 items"),
    ];
    assert_eq!(rows(&view), texts(&files));

    // Expanded, a file lists its items with their lines; Refresh keeps it so.
    let main = row_id(&view, "src/main.rs");
    app.click(cx, &main, 2);
    let expanded = [
        ("notes.txt", "1 item"),
        ("src/lib.rs", "1 item"),
        ("src/main.rs", "2 items"),
        ("  TODO: write it", "line 2"),
        ("  FIXME(ana): broken", "line 3"),
    ];
    let view = until_view(cx, &panel, "the items", |view| {
        rows(view) == texts(&expanded)
    });
    assert_valid(&view);
    let tones: Vec<Tone> = ["TODO: write it", "FIXME(ana): broken"]
        .iter()
        .map(
            |label| match &node(&view, &row_id(&view, label)).unwrap().kind {
                NodeKind::TreeItem(item) => item.tone,
                other => panic!("{other:?}"),
            },
        )
        .collect();
    assert_eq!(tones, [Tone::Accent, Tone::Error]);

    // Refresh scans again, and a file changed outside the editor is seen.
    write(&app.root, "docs/plain.md", "XXX: added\n");
    app.press_button(cx, &panel);
    until_view(cx, &panel, "the refresh", |view| {
        idle(view) && status(view) == "5 TODOs in 4 files." && rows(view)[1..] == texts(&expanded)
    });

    // The settings' keywords and globs are the scan's, and changing them
    // scans again.
    app.set_settings(
        cx,
        "[plugins.\"tenmoku.todos\"]\nkeywords = [\"MINE\", \"XXX\", \"HACK\"]\nexclude = [\"src/l*.rs\"]\n",
    );
    until_view(cx, &panel, "the scan under the new settings", |view| {
        rows(view) == texts(&[("docs/plain.md", "1 item"), ("notes.txt", "1 item")])
    });
    assert_eq!(state_of(cx), Some(PluginState::Running));
}

#[gpui::test]
fn first_party_todos_refreshes_on_save(cx: &mut TestAppContext) {
    let app = app(cx, "", project);
    let panel = app.open(cx);
    until_view(cx, &panel, "the scan", |view| {
        idle(view) && status(view) == "4 TODOs in 3 files."
    });
    // Another file changes too: a save looks in the saved one only.
    write(&app.root, "docs/plain.md", "TODO: not saved here\n");
    let file = app.root.join("src/lib.rs");
    cx.update_window(app.window, |_, window, cx| {
        let pane = app.workbench.read(cx).pane().clone();
        pane.update(cx, |pane, cx| pane.open(file.clone(), window, cx))
    })
    .unwrap();
    until(cx, "the file to open", |cx| {
        app.opened(cx).is_some_and(|(path, _)| path == file)
    });
    let edit = |cx: &mut TestAppContext, text: &str| {
        let saving = cx.update_window(app.window, |_, window, cx| {
            let editor = app.workbench.read(cx).active_editor(cx).unwrap().clone();
            editor.update(cx, |editor, cx| {
                (editor.model_mut().buffer_mut()).edit([(0..0, text)], Origin::User);
                editor.save(window, cx)
            })
        });
        draw(cx, &app);
        drop(saving);
    };
    edit(cx, "// BUG: typed\n");
    let saved = |view: &View| idle(view) && status(view) == "5 TODOs in 3 files.";
    until_view(cx, &panel, "the saved file's items", saved);
    let view = until_view(cx, &panel, "the saved file's items", saved);
    assert!(rows(&view).contains(&("src/lib.rs".to_owned(), "2 items".to_owned())));

    // Saved while the panel is hidden, it is looked in once it next shows.
    app.click_rail(cx);
    edit(cx, "// BUG: again\n");
    app.click_rail(cx);
    until_view(cx, &panel, "the items saved meanwhile", |view| {
        idle(view) && status(view) == "6 TODOs in 3 files."
    });
}

#[gpui::test]
fn first_party_todos_scans_a_big_tree_to_its_files(cx: &mut TestAppContext) {
    // Only the scan is checked: nothing is clicked or opened while the panel
    // holds this many rows, as a draw that long would stall a call that waits
    // on the main thread past its real deadline.
    let app = app(cx, "", |root| {
        project(root);
        for file in 0..1_200 {
            write(
                root,
                &format!("zz/{:02}/file-{file:04}.rs", file % 20),
                "// TODO: one\n// FIXME: two\n// HACK: three\n// XXX: four\n",
            );
        }
    });
    let panel = app.open(cx);
    let view = until_view(cx, &panel, "the scan", |view| {
        idle(view) && status(view) == "4804 TODOs in 1203 files."
    });
    assert_valid(&view);
    // The files alone are in the tree, until one is expanded.
    assert_eq!(rows(&view).len(), 1_203);
    assert_eq!(state_of(cx), Some(PluginState::Running));
}

#[gpui::test]
fn first_party_todos_panel_lists_and_opens(cx: &mut TestAppContext) {
    let app = app(cx, "", project);
    let panel = app.open(cx);
    let view = until_view(cx, &panel, "the scan", |view| {
        idle(view) && status(view) == "4 TODOs in 3 files."
    });
    assert_valid(&view);
    assert_eq!(rows(&view).len(), 3);

    // A file expanded shows its items, and a double click on one opens it
    // with its keyword selected.
    let main = row_id(&view, "src/main.rs");
    app.click(cx, &main, 2);
    let view = until_view(cx, &panel, "the items", |view| rows(view).len() == 5);
    assert_eq!(app.opened(cx), None, "expanding opens nothing");
    app.click(cx, &row_id(&view, "FIXME(ana): broken"), 2);
    let file = app.root.join("src/main.rs");
    until(cx, "the place", |cx| {
        app.opened(cx) == Some((file.clone(), "FIXME".to_owned()))
    });
    // The host may have shown a later view: the ids are kept.
    app.click(cx, &row_id(&view, "TODO: write it"), 2);
    until(cx, "the other place in it", |cx| {
        app.opened(cx) == Some((file.clone(), "TODO".to_owned()))
    });

    // By keyboard: the row below the open file's items, after it is
    // collapsed, expanded and opened. Its file starts with a mark.
    app.click(cx, &row_id(&view, "notes.txt"), 2);
    let view = until_view(cx, &panel, "the notes' item", |view| {
        rows(view).contains(&("  TODO: first".to_owned(), "line 1".to_owned()))
    });
    app.click(cx, &row_id(&view, "notes.txt"), 1);
    app.press(cx, "down enter");
    let notes = app.root.join("notes.txt");
    until(cx, "the notes", |cx| {
        app.opened(cx) == Some((notes.clone(), "TODO".to_owned()))
    });

    // A file gone since is said to be, and nothing opens.
    fs::remove_file(app.root.join("src/lib.rs")).unwrap();
    app.click(cx, &row_id(&view, "src/lib.rs"), 2);
    let view = until_view(cx, &panel, "the lib's item", |view| {
        rows(view).contains(&("  HACK: hold it together".to_owned(), "line 1".to_owned()))
    });
    app.click(cx, &row_id(&view, "HACK: hold it together"), 2);
    until_view(cx, &panel, "why it didn't open", |view| {
        matches!(node(view, "note").map(|node| &node.kind),
            Some(NodeKind::Text(text)) if text.text == "Can't open src/lib.rs.")
    });
    assert_eq!(app.opened(cx), Some((notes, "TODO".to_owned())));
    assert_eq!(state_of(cx), Some(PluginState::Running));
}

#[gpui::test]
fn first_party_todos_respects_job_cancel(cx: &mut TestAppContext) {
    // 1000 names of one 2 MB file, seconds of scanning; the second scan has
    // only the small ones.
    const BIG: usize = 1_000;
    let app = app(cx, "", |root| {
        project(root);
        let line = "let todo = not_one(of, the, keywords); // nothing here\n";
        let text = line.repeat((2 << 20) / line.len() - 1) + "// TODO: at the end\n";
        assert!(text.len() as u64 <= 2 << 20);
        write(root, "huge/0.rs", text);
        for link in 1..BIG {
            fs::hard_link(root.join("huge/0.rs"), root.join(format!("huge/{link}.rs"))).unwrap();
        }
    });
    let panel = app.open(cx);
    let running = until_view(cx, &panel, "the scan's progress", |view| {
        status(view).starts_with("Scanning… ") && node(view, "cancel").is_some()
    });
    assert_valid(&running);
    let cancelled = Instant::now();
    app.press_button(cx, &panel);
    let view = until_view(cx, &panel, "the cancelled scan", idle);
    // A job that went on would be stopped once its grace is over: this one
    // stopped by itself.
    let took = cancelled.elapsed();
    assert!(took < CANCEL_GRACE, "{took:?} to stop");
    assert_valid(&view);
    assert_eq!(status(&view), "Scan cancelled.");
    assert_eq!(rows(&view), []);
    assert_eq!(state_of(cx), Some(PluginState::Running));

    // It isn't started again by itself, as by showing the panel again.
    app.click_rail(cx);
    app.click_rail(cx);
    std::thread::sleep(Duration::from_millis(100));
    let view = until_view(cx, &panel, "the panel again", |_| true);
    assert_eq!(status(&view), "Scan cancelled.");

    // Refresh does, and it ends as any other.
    fs::remove_dir_all(app.root.join("huge")).unwrap();
    app.press_button(cx, &panel);
    until_view(cx, &panel, "the second scan", |view| {
        idle(view) && status(view) == "4 TODOs in 3 files."
    });
}

#[gpui::test]
fn first_party_todos_opens_places_as_the_editor_decodes_them(cx: &mut TestAppContext) {
    let app = app(cx, "", |root| {
        write(root, "mac.txt", "x\rTODO: lone\r");
        // Windows-1252.
        write(
            root,
            "latin.txt",
            b"un caf\xe9, d\xe9j\xe0 vu\n\xe9 FIXME: legacy\n",
        );
        let wide: Vec<u8> = ([0xfeff].into_iter())
            .chain("é\n\u{e9} HACK: wide\n".encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        write(root, "wide.txt", wide);
    });
    let panel = app.open(cx);
    until_view(cx, &panel, "the scan", |view| {
        idle(view) && status(view) == "3 TODOs in 3 files."
    });
    for (file, label, keyword) in [
        ("mac.txt", "TODO: lone", "TODO"),
        ("latin.txt", "FIXME: legacy", "FIXME"),
        ("wide.txt", "HACK: wide", "HACK"),
    ] {
        let view = until_view(cx, &panel, "the file", |_| true);
        app.click(cx, &row_id(&view, file), 2);
        let view = until_view(cx, &panel, "its item", |view| {
            rows(view).iter().any(|row| row.0 == format!("  {label}"))
        });
        assert!(rows(&view).contains(&(format!("  {label}"), "line 2".to_owned())));
        app.click(cx, &row_id(&view, label), 2);
        let path = app.root.join(file);
        until(cx, "the place", |cx| {
            app.opened(cx) == Some((path.clone(), keyword.to_owned()))
        });
    }
}

#[gpui::test]
fn first_party_todos_recovers_a_cancelled_settings_scan(cx: &mut TestAppContext) {
    const BIG: usize = 1_000;
    let settings = |keywords: &str, exclude: &str| {
        format!("[plugins.\"tenmoku.todos\"]\nkeywords = [{keywords}]\nexclude = [{exclude}]\n")
    };
    let app = app(cx, &settings("\"TODO\"", "\"huge\""), |root| {
        write(root, "a.rs", "// TODO: old\n// MINE: new\n");
        write(root, "b.rs", "// TODO: old\n");
        let line = "let todo = not_one(of, the, keywords); // nothing here\n";
        write(root, "huge/0.rs", line.repeat((2 << 20) / line.len() - 1));
        for link in 1..BIG {
            fs::hard_link(root.join("huge/0.rs"), root.join(format!("huge/{link}.rs"))).unwrap();
        }
    });
    let panel = app.open(cx);
    until_view(cx, &panel, "the scan", |view| {
        idle(view) && status(view) == "2 TODOs in 2 files."
    });
    app.set_settings(cx, &settings("\"MINE\"", ""));
    until_view(cx, &panel, "the settings' scan", |view| {
        status(view).starts_with("Scanning") && node(view, "cancel").is_some()
    });
    app.press_button(cx, &panel);
    let cancelled = "Scan cancelled. 2 TODOs in 2 files.";
    until_view(cx, &panel, "the cancelled scan", |view| {
        idle(view) && status(view) == cancelled
    });
    app.click_rail(cx);
    app.click_rail(cx);
    std::thread::sleep(Duration::from_millis(100));
    let view = until_view(cx, &panel, "the panel again", |_| true);
    assert_eq!(status(&view), cancelled);

    // A save resumes it, and it is every file again, under the new settings.
    fs::remove_dir_all(app.root.join("huge")).unwrap();
    let file = app.root.join("b.rs");
    cx.update_window(app.window, |_, window, cx| {
        let pane = app.workbench.read(cx).pane().clone();
        pane.update(cx, |pane, cx| pane.open(file.clone(), window, cx))
    })
    .unwrap();
    until(cx, "the file to open", |cx| {
        app.opened(cx).is_some_and(|(path, _)| path == file)
    });
    let saving = cx.update_window(app.window, |_, window, cx| {
        let editor = app.workbench.read(cx).active_editor(cx).unwrap().clone();
        editor.update(cx, |editor, cx| {
            (editor.model_mut().buffer_mut()).edit([(0..0, "\n")], Origin::User);
            editor.save(window, cx)
        })
    });
    draw(cx, &app);
    drop(saving);
    until_view(cx, &panel, "the whole scan", |view| {
        idle(view) && status(view) == "1 TODO in 1 file."
    });
}
