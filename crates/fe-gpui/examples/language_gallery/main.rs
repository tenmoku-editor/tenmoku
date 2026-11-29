//! The language gallery: every built-in and first-party WebAssembly
//! language's sample, rendered in the editor in dark and light, on one
//! static page (`fe_language_gallery`).
//!
//! ```text
//! cargo run -p fe-gpui --example language_gallery -- --out target/language-gallery
//! cargo run -p fe-gpui --example language_gallery -- --themes dark --lang rust,blade
//! cargo run -p fe-gpui --example language_gallery -- --check   # fail on unlisted problems
//! ```
//!
//! Each sample is drawn as the screenshot scenes are
//! (`examples/screenshots/scenes.rs`, TESTING.md "Screenshots"): an
//! `EditorView` in an 800×480 off-screen window, gutter on, the bundled code
//! font pinned, drawn until its highlights and injections settle. The
//! WebAssembly grammars come from `target/grammar-wasm/`, which
//! `scripts/build-grammar-wasm.sh` builds; one not built is drawn plain, with
//! a problem. macOS draws with Metal; elsewhere GPUI's headless context draws
//! with wgpu, which needs a Vulkan device (Mesa's lavapipe): without one the
//! run prints `skipped` and exits 0. Output stays under `target/`.

use std::{
    cell::RefCell,
    io::Cursor,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

use fe_buffer::Buffer;
use fe_config::theme::EditorPalette;
use fe_editor::EditorModel;
use fe_gpui::{EditorSettings, EditorTheme, EditorView};
use fe_language_gallery::{Options, Renderer, Sample, Size, Theme, generate};
use gpui::{AppContext as _, px, size};
use kiln_platform::screenshots::{Offscreen as _, OffscreenApp, Settle, offscreen_app};

/// Pinned so renders don't depend on which fonts are installed, as the
/// screenshot goldens are: the bundled code family, which [`main`] registers.
const FONT_FAMILY: &str = fe_fonts::CODE;

const USAGE: &str =
    "usage: language_gallery [--out DIR] [--themes dark,light] [--lang ID,...] [--check]";

/// The editor in an off-screen window, drawing each sample.
struct EditorRenderer {
    cx: RefCell<OffscreenApp>,
}

impl Renderer for EditorRenderer {
    fn render(&self, sample: &Sample, theme: Theme, size: Size) -> Result<Vec<u8>, String> {
        let image = capture(&mut self.cx.borrow_mut(), sample, theme, size)
            .map_err(|error| error.to_string())?;
        let mut png = Vec::new();
        (image.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png))
            .map_err(|error| error.to_string())?;
        Ok(png)
    }
}

/// `sample` in an editor highlighting it as its language, in `theme`, once
/// the background work its frames start (parsing, loading injected
/// languages) has landed.
fn capture(
    cx: &mut OffscreenApp,
    sample: &Sample,
    theme: Theme,
    logical: Size,
) -> kiln_platform::screenshots::Result<image::RgbaImage> {
    let model = EditorModel::new(Buffer::new(&sample.text), Some(sample.path.clone()));
    let id = sample.id.clone();
    let window_size = size(px(logical.width as f32), px(logical.height as f32));
    let window = cx.open_offscreen_window(window_size, |_, cx| {
        let palette = match theme {
            Theme::Dark => EditorPalette::fastedit_dark(),
            Theme::Light => EditorPalette::fastedit_light(),
        };
        let editor_theme = EditorTheme {
            font_family: FONT_FAMILY.into(),
            ..EditorTheme::from_palette(palette, &EditorSettings::default(), cx)
        };
        cx.new(|cx| {
            let mut view = EditorView::new(model, editor_theme, cx);
            view.set_gutter(true, cx);
            // As its language, whatever its path says: `gitcommit`'s sample
            // has no name the detection knows.
            view.set_language(Some(&id), cx);
            view
        })
    })?;
    let view = window.entity(cx)?;
    let mut settle = Settle::new();
    settle.observe(&view, cx);
    Ok(settle.capture(cx, window.into())?.0)
}

struct Args {
    out: PathBuf,
    themes: Vec<Theme>,
    languages: Vec<String>,
    check: bool,
}

impl Args {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
        let mut parsed = Args {
            out: PathBuf::from("target/language-gallery"),
            themes: Theme::ALL.to_vec(),
            languages: Vec::new(),
            check: false,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .ok_or_else(|| format!("{arg} needs a value\n{USAGE}"))
            };
            match arg.as_str() {
                "--out" => parsed.out = PathBuf::from(value()?),
                "--themes" => {
                    parsed.themes = (value()?.split(','))
                        .map(|name| {
                            Theme::parse(name.trim())
                                .ok_or_else(|| format!("no theme {name:?}: dark or light"))
                        })
                        .collect::<Result<_, _>>()?;
                }
                "--lang" => {
                    parsed.languages = (value()?.split(','))
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
                "--check" => parsed.check = true,
                "-h" | "--help" => return Err(USAGE.to_owned()),
                _ => return Err(format!("unknown argument {arg:?}\n{USAGE}")),
            }
        }
        if parsed.themes.is_empty() {
            return Err(format!("--themes names none\n{USAGE}"));
        }
        Ok(parsed)
    }
}

/// The repository: two up from fe-gpui, read at run time.
fn repository() -> PathBuf {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR")
        .map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from);
    manifest.join("../..")
}

fn main() -> ExitCode {
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let mut cx = offscreen_app(Arc::new(fe_ui::Assets));
    cx.update_app(fe_gpui::init);
    if let Err(error) = cx.update_app(|cx| cx.text_system().add_fonts(fe_fonts::all())) {
        eprintln!("the bundled fonts weren't registered: {error:#}");
        return ExitCode::FAILURE;
    }
    let renderer = EditorRenderer {
        cx: RefCell::new(cx),
    };
    // Off macOS, a headless renderer needs a Vulkan device: without one the
    // first render fails, and there's nothing to draw with.
    if !cfg!(target_os = "macos") {
        let probe = Sample {
            id: "rust".to_owned(),
            path: PathBuf::from("probe.rs"),
            text: "fn main() {}\n".to_owned(),
        };
        let small = Size {
            width: 80,
            height: 40,
        };
        if let Err(error) = renderer.render(&probe, Theme::Dark, small) {
            println!("skipped: no headless renderer here (it needs a Vulkan device): {error}");
            return ExitCode::SUCCESS;
        }
    }
    let mut options = Options::new(&repository(), &args.out);
    options.themes = args.themes;
    options.languages = args.languages;
    options.label = |id| fe_gpui::pane_item::status::language_label(id).to_string();
    options.progress = |step| println!("{step}");
    let manifest = match generate(&renderer, &options) {
        Ok(manifest) => manifest,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    report(&options, &manifest, &args.out);
    let unlisted = manifest.unlisted_problems();
    if args.check && !unlisted.is_empty() {
        eprintln!(
            "error: {} problems known-problems.toml doesn't list:",
            unlisted.len()
        );
        for problem in &unlisted {
            eprintln!("  {problem}");
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// What was written, the problems, and the allowlist's entries that no
/// longer happen.
fn report(options: &Options, manifest: &fe_language_gallery::Manifest, out: &Path) {
    let problems: usize = (manifest.languages.iter())
        .map(|entry| entry.problems.len())
        .sum();
    let unlisted = manifest.unlisted_problems();
    for problem in &unlisted {
        println!("problem: {problem}");
    }
    for stale in options.known.stale(manifest) {
        println!("known-problems.toml lists {stale}, which no longer happens: remove it");
    }
    println!(
        "wrote {}: {} languages, {problems} problems ({} not in known-problems.toml)",
        out.join("index.html").display(),
        manifest.languages.len(),
        unlisted.len()
    );
}
