//! The scenes and their capture, with the Metal renderer: macOS only.

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

use fe_config::{SettingsStore, themes};
use fe_editor::EditorModel;
use fe_gpui::{EditorPalette, EditorSettings, EditorTheme};
use fe_ui::{Theme, ThemeData};
use fe_workbench::{Launch, Workbench};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Focusable as _, Pixels, Size,
    VisualTestAppContext, Window, WindowHandle, px, size,
};
use kiln_platform::{
    config::{ConfigService, batch_channel},
    screenshots::{Goldens, Result, RgbaImage, Settle, exit_code, render_args},
};

/// The window size of the scene, in logical pixels.
pub(crate) const SCENE_SIZE: Size<Pixels> = size(px(1000.), px(600.));

/// Pinned so goldens don't depend on which fonts are installed (TESTING.md):
/// the bundled code family, which `fe_workbench::init` registers.
const FONT_FAMILY: &str = fe_fonts::CODE;

pub(crate) const SCENE: &str = "workbench";

pub(crate) const MAIN_RS: &str = r#"mod util;

use std::collections::HashMap;

/// Counts the words in each line of the input.
fn main() {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for line in std::env::args().skip(1) {
        *counts.entry(line.clone()).or_default() += line.split_whitespace().count();
    }
    println!("{counts:?}");
}
"#;

/// Writes the demo project into `<parent>/demo`, so the root's name is fixed,
/// and returns its path.
pub(crate) fn write_project(parent: &Path) -> Result<PathBuf> {
    let root = parent.join("demo");
    fs::create_dir_all(root.join("src/util"))?;
    fs::create_dir_all(root.join("target"))?;
    for (rel, text) in [
        ("src/main.rs", MAIN_RS),
        ("src/lib.rs", "pub mod util;\n"),
        ("src/util/mod.rs", "pub fn util() {}\n"),
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        ),
        ("README.md", "# demo\n\nA small project to look at.\n"),
        (".gitignore", "target/\n"),
        ("target/out", ""),
    ] {
        fs::write(root.join(rel), text)?;
    }
    Ok(root)
}

/// The bundled theme `theme`'s data and editor palette.
pub(crate) fn bundled_theme(theme: &str) -> Result<(ThemeData, EditorPalette)> {
    let theme = themes::find(theme).ok_or("a bundled theme")?.file();
    let data = ThemeData::from_file(&theme);
    let (palette, warnings) = EditorPalette::for_theme(&data);
    assert_eq!(warnings, [] as [String; 0], "the bundled theme's tables");
    Ok((data, palette))
}

/// Puts the bundled theme `theme` in use, the UI's and the editors'. Returns
/// its palette for [`capture_with`].
pub(crate) fn use_theme(cx: &mut VisualTestAppContext, theme: &str) -> Result<EditorPalette> {
    let (data, palette) = bundled_theme(theme)?;
    cx.update(|cx| {
        fe_ui::set_theme(cx, Theme::new(data));
        fe_gpui::set_editor_palette(cx, Arc::new(palette.clone()));
    });
    Ok(palette)
}

/// Starts kiln's config service on a user settings file `parent/settings.toml`
/// holding `settings`, and puts the bundled theme `theme` in use. Returns that
/// theme's palette for [`capture_with`].
pub(crate) fn use_settings(
    cx: &mut VisualTestAppContext,
    parent: &Path,
    theme: &str,
    settings: &str,
) -> Result<EditorPalette> {
    let user = parent.join("settings.toml");
    fs::write(&user, settings)?;
    let store = SettingsStore::load(Some(user), None).into_inner();
    // Nothing changes the file, so nothing need send a batch.
    let (_, batches) = batch_channel();
    cx.update(|cx| {
        ConfigService::new()
            .settings(store)
            .start_with(batches, cx)
            .detach();
    });
    use_theme(cx, theme)
}

/// Opens `root` in a workbench, off screen, with `src/` expanded and
/// `README.md` and `src/main.rs` open, then renders it once the background
/// work its frames start (the listing, loading languages, parsing) has landed.
/// `palette` gives the editors their colours.
pub(crate) fn capture(
    cx: &mut VisualTestAppContext,
    root: &Path,
    size: Size<Pixels>,
    open_demo: bool,
    palette: &EditorPalette,
) -> Result<RgbaImage> {
    capture_with(cx, root, size, open_demo, palette, |_, _, _| {})
}

/// [`capture`], with `before` run in the workbench once it's open, before the
/// first frame: to put something over it.
pub(crate) fn capture_with(
    cx: &mut VisualTestAppContext,
    root: &Path,
    size: Size<Pixels>,
    open_demo: bool,
    palette: &EditorPalette,
    before: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>),
) -> Result<RgbaImage> {
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let build = move |theme, window: &mut Window, cx: &mut App| {
        cx.new(|cx| Workbench::new(launch, theme, EditorSettings::default(), window, cx))
    };
    let demo = open_demo.then_some(root);
    capture_built(cx, size, palette, build, demo, before)
}

/// [`capture_with`], the workbench made by `build` from the scene's editor
/// theme, with the demo files opened if `demo` is its root.
pub(crate) fn capture_built(
    cx: &mut VisualTestAppContext,
    size: Size<Pixels>,
    palette: &EditorPalette,
    build: impl FnOnce(EditorTheme, &mut Window, &mut App) -> gpui::Entity<Workbench>,
    demo: Option<&Path>,
    before: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>),
) -> Result<RgbaImage> {
    capture_driven(cx, size, palette, build, demo, |cx, window, workbench| {
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |workbench, cx| before(workbench, window, cx));
        })?;
        Ok(())
    })
}

/// [`capture_built`], with `drive` run on the open window before the first
/// frame is waited for: to type in it and press keys.
pub(crate) fn capture_driven(
    cx: &mut VisualTestAppContext,
    size: Size<Pixels>,
    palette: &EditorPalette,
    build: impl FnOnce(EditorTheme, &mut Window, &mut App) -> gpui::Entity<Workbench>,
    demo: Option<&Path>,
    drive: impl FnOnce(
        &mut VisualTestAppContext,
        AnyWindowHandle,
        &gpui::Entity<Workbench>,
    ) -> Result<()>,
) -> Result<RgbaImage> {
    let window = cx.open_offscreen_window(size, |window, cx| {
        let theme = EditorTheme {
            font_family: FONT_FAMILY.into(),
            ..EditorTheme::from_palette(palette, &EditorSettings::default(), cx)
        };
        let workbench = build(theme, window, cx);
        workbench.update(cx, |workbench, cx| workbench.set_title_bar(true, cx));
        workbench
    })?;
    let workbench = cx.update_window(window.into(), |view, window, cx| {
        let workbench = view.downcast::<Workbench>().expect("a workbench");
        window.focus(&workbench.focus_handle(cx), cx);
        workbench
    })?;
    if let Some(root) = demo {
        open_files(cx, window, &workbench, root)?;
    }
    drive(cx, window.into(), &workbench)?;
    // Views notify themselves when background work lands. Draw until a frame
    // and everything it started leave the workbench, its panel and its
    // editors quiet: that frame shows the result.
    let mut settle = Settle::new();
    settle.observe(&workbench, cx);
    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    settle.observe(&panel, cx);
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    settle.observe(&pane, cx);
    let editors: Vec<_> = pane.read_with(cx, |pane, _| {
        pane.tabs()
            .iter()
            .map(|tab| tab.editor().unwrap().clone())
            .collect()
    });
    for editor in editors {
        settle.observe(&editor, cx);
    }
    Ok(settle.capture(cx, window.into())?.0)
}

/// Opens `README.md`, then `src/main.rs` (active, focused, caret at the
/// start), and selects `main.rs` in the tree, which expands `src/`.
fn open_files(
    cx: &mut VisualTestAppContext,
    window: WindowHandle<Workbench>,
    workbench: &gpui::Entity<Workbench>,
    root: &Path,
) -> Result<()> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    for rel in ["README.md", "src/main.rs"] {
        let path = root.join(rel);
        let model = EditorModel::open(&path).map_err(|error| format!("{rel}: {error}"))?;
        pane.update(cx, |pane, cx| pane.add(model, cx));
    }
    let main_rs = root.join("src/main.rs");
    workbench
        .read_with(cx, |workbench, _| workbench.panel().clone())
        .update(cx, |panel, cx| panel.reveal(main_rs, cx));
    cx.update_window(window.into(), |_, window, cx| {
        let ix = pane.read(cx).tabs().len() - 1;
        pane.update(cx, |pane, cx| pane.activate(ix, window, cx));
    })?;
    cx.run_until_parked();
    Ok(())
}

/// This example's goldens.
pub(crate) fn goldens() -> Goldens {
    Goldens::new(env!("CARGO_MANIFEST_DIR"), "examples/screenshots/golden")
}

/// A project tree's scenes, `<name>_dark` and `<name>_light`: the default
/// dark and light themes, the Start page off (it would fill the empty pane,
/// and its recent folders list the scene's temporary directory), and the
/// default `workbench.icon_theme`. `files` are written, empty, under a `demo`
/// folder, their folders made as needed, and the tree shows `reveal`
/// revealed, in a window of `size`. Returns whether both matched their
/// goldens.
pub(crate) fn check_tree(
    cx: &mut VisualTestAppContext,
    name: &str,
    size: Size<Pixels>,
    files: &[&str],
    reveal: &str,
) -> Result<bool> {
    let goldens = goldens();
    let mut matched = true;
    for (mode, theme, settings) in [
        (
            "dark",
            themes::DEFAULT_DARK,
            "[workbench]\nstart_page = false\n",
        ),
        (
            "light",
            themes::DEFAULT_LIGHT,
            "[theme]\nmode = \"light\"\n\n[workbench]\nstart_page = false\n",
        ),
    ] {
        let parent = tempfile::tempdir()?;
        let root = parent.path().join("demo");
        for rel in files {
            let path = root.join(rel);
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(path, "")?;
        }
        let palette = use_settings(cx, parent.path(), theme, settings)?;
        let reveal = root.join(reveal);
        let image = capture_with(cx, &root, size, false, &palette, |workbench, _, cx| {
            let panel = workbench.panel().clone();
            panel.update(cx, |panel, cx| panel.reveal(reveal, cx));
        })?;
        matched &= goldens.check(&format!("{name}_{mode}"), &image)?;
    }
    Ok(matched)
}

/// Renders the scene, in the default dark theme (Yohen), and compares it with
/// its golden, or rewrites the golden. Returns whether it matched. Failures go
/// to the output directory fe-gpui's scenes share, as `workbench.actual.png`
/// and `workbench.diff.png`.
fn check_scene(cx: &mut VisualTestAppContext) -> Result<bool> {
    let goldens = goldens();
    let parent = tempfile::tempdir()?;
    let root = write_project(parent.path())?;
    let palette = use_theme(cx, themes::DEFAULT_DARK)?;
    let image = capture(cx, &root, SCENE_SIZE, true, &palette)?;
    goldens.check(SCENE, &image)
}

/// `render <out.png> <dir> [--size WxH]`: the folder in a workbench, with
/// nothing opened, in the default dark theme.
fn render(cx: &mut VisualTestAppContext, args: &[String]) -> Result<()> {
    let usage = "usage: screenshots render <out.png> <dir> [--size WxH]";
    let (out, dir, size) = render_args(args, SCENE_SIZE, usage)?;
    let root = std::path::absolute(dir)?;
    let palette = use_theme(cx, themes::DEFAULT_DARK)?;
    capture(cx, &root, size, false, &palette)?.save(out)?;
    println!("wrote {out}");
    Ok(())
}

pub(crate) fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cx = VisualTestAppContext::with_asset_source(
        gpui_platform::current_platform(false),
        Arc::new(fe_ui::Assets),
    );
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
    });
    exit_code(match args.first().map(String::as_str) {
        Some("render") => render(&mut cx, &args[1..]).map(|()| true),
        Some("audit") => crate::audit_scenes::main(&mut cx, &args[1..]),
        // The setup, icon and Kohiki scenes last: they leave their
        // settings, theme and icon set in use.
        None => check_scene(&mut cx)
            .and_then(|matched| Ok(crate::token_probe::check(&mut cx)? && matched))
            .and_then(|matched| Ok(crate::markdown_scene::check(&mut cx)? && matched))
            .and_then(|matched| Ok(crate::plugin_panel_scene::check(&mut cx)? && matched))
            .and_then(|matched| Ok(crate::remote_scene::check(&mut cx)? && matched))
            .and_then(|matched| Ok(crate::setup_scene::check(&mut cx)? && matched))
            .and_then(|matched| Ok(crate::icons_scene::check(&mut cx)? && matched))
            .and_then(|matched| Ok(crate::language_icons_scene::check(&mut cx)? && matched))
            .and_then(|matched| Ok(crate::kohiki_scene::check(&mut cx)? && matched))
            // Last of all: its trust file can't be unset.
            .and_then(|matched| Ok(crate::restricted_scene::check(&mut cx)? && matched)),
        Some(_) => {
            Err("usage: screenshots [render <out.png> <dir> [--size WxH] | audit <out-dir>]".into())
        }
    })
}
