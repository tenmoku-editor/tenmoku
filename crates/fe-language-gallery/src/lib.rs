//! The language gallery: every supported language's sample, rendered in the
//! editor in each theme, on one static page (`index.html`, with
//! `manifest.json` beside it and the renders in `img/<id>.<theme>.png`).
//!
//! [`collect`] finds the languages and their samples: the built-in ones
//! (those compiled into this build, [`fe_syntax::language_names`]), whose
//! samples are fe-syntax's golden ones, and the first-party WebAssembly ones,
//! a directory each under `extensions/grammars/`. A language in both is
//! listed once, as built in. [`generate`] registers the WebAssembly grammars
//! from their built modules (`scripts/build-grammar-wasm.sh` writes them to
//! `target/grammar-wasm/`), parses and highlights each sample with its
//! language's real driver to find its [`Problem`]s, has a [`Renderer`] draw it
//! in each [`Theme`], and writes the page ([`render_index`]).
//!
//! Rendering needs a real window, so it's the caller's: fe-gpui's
//! `language_gallery` example draws with the screenshot harness. This crate
//! has no GPUI, and its tests render with a stub.

mod html;
mod known;
mod problems;
mod sources;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

pub use html::render_index;
pub use known::KnownProblems;
pub use sources::Sources;

/// `manifest.json`'s format, raised when a field changes meaning.
pub const SCHEMA: u32 = 1;

/// Each render's size in logical pixels: the screenshot scenes' window.
pub const SIZE: Size = Size {
    width: 800,
    height: 480,
};

/// A render's size, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// The editor themes a sample is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Dark,
    Light,
}

impl Theme {
    pub const ALL: [Theme; 2] = [Theme::Dark, Theme::Light];

    /// As file names and `--themes` write it: `dark`.
    pub fn name(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
        }
    }

    pub fn parse(name: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|theme| theme.name() == name)
    }
}

/// Where a language's grammar comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Compiled into the app.
    Native,
    /// A first-party WebAssembly grammar, installed from the registry.
    Wasm,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Native => "native",
            Kind::Wasm => "wasm",
        }
    }
}

/// What's wrong with a language's sample or its render.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProblemKind {
    /// The language has no sample.
    NoSample,
    /// Its WebAssembly module isn't built, so it's drawn as plain text.
    NoModule,
    /// Its module or queries didn't load.
    NotLoaded,
    /// The sample's tree has an ERROR or MISSING node, or the parse stopped.
    ParseError,
    /// Not one span of the sample is highlighted.
    NoHighlights,
    /// The renderer failed for a theme.
    NotRendered,
}

impl ProblemKind {
    pub const ALL: [ProblemKind; 6] = [
        ProblemKind::NoSample,
        ProblemKind::NoModule,
        ProblemKind::NotLoaded,
        ProblemKind::ParseError,
        ProblemKind::NoHighlights,
        ProblemKind::NotRendered,
    ];

    /// As the manifest and `known-problems.toml` write it: `parse-error`.
    pub fn name(self) -> &'static str {
        match self {
            ProblemKind::NoSample => "no-sample",
            ProblemKind::NoModule => "no-module",
            ProblemKind::NotLoaded => "not-loaded",
            ProblemKind::ParseError => "parse-error",
            ProblemKind::NoHighlights => "no-highlights",
            ProblemKind::NotRendered => "not-rendered",
        }
    }

    pub fn parse(name: &str) -> Option<ProblemKind> {
        ProblemKind::ALL
            .into_iter()
            .find(|kind| kind.name() == name)
    }
}

/// One problem with a language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub kind: ProblemKind,
    /// Where or why: `ERROR at 12:5`.
    pub detail: String,
    /// The allowlist's reason, when `known-problems.toml` lists it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<String>,
}

impl Problem {
    pub fn new(kind: ProblemKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            known: None,
        }
    }
}

/// One language's card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Its fe-syntax name: `rust`, `blade`.
    pub id: String,
    /// What people call it: `Rust`, `Blade`.
    pub name: String,
    pub kind: Kind,
    /// Without the dot; compound ones (`blade.php`) whole.
    pub extensions: Vec<String>,
    /// Whole file names it's chosen for.
    pub file_names: Vec<String>,
    /// The registry packs its extension is in, its main pack first.
    pub packs: Vec<String>,
    /// Its extension's SPDX licence, if it has an extension.
    pub license: Option<String>,
    /// Where its grammar's source is: a repository at a commit, or a crate.
    pub source: Option<String>,
    /// The sample, relative to the repository, with `/` separators.
    pub sample: Option<String>,
    /// Each theme's render, relative to the page: `img/<id>.<theme>.png`.
    pub images: BTreeMap<Theme, String>,
    pub problems: Vec<Problem>,
}

/// `manifest.json`: every card, sorted by id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    /// The themes rendered, the page's first shown first.
    pub themes: Vec<Theme>,
    pub languages: Vec<Entry>,
}

impl Manifest {
    pub fn to_json(&self) -> String {
        let mut json = serde_json::to_string_pretty(self).expect("a manifest serializes");
        json.push('\n');
        json
    }

    pub fn parse(json: &str) -> Result<Manifest, String> {
        serde_json::from_str(json).map_err(|error| format!("manifest.json: {error}"))
    }

    /// Every problem the allowlist doesn't list, as `<id>: <kind> (<detail>)`:
    /// what `--check` fails on.
    pub fn unlisted_problems(&self) -> Vec<String> {
        (self.languages.iter())
            .flat_map(|entry| {
                (entry.problems.iter())
                    .filter(|problem| problem.known.is_none())
                    .map(move |problem| {
                        format!("{}: {} ({})", entry.id, problem.kind.name(), problem.detail)
                    })
            })
            .collect()
    }
}

/// A language's sample, as a [`Renderer`] is given it.
#[derive(Clone, Debug)]
pub struct Sample {
    /// The language to highlight it as: its fe-syntax name.
    pub id: String,
    pub path: PathBuf,
    pub text: String,
}

/// Draws a sample in the editor.
pub trait Renderer {
    /// A PNG of `sample` in an editor `size` logical pixels big, in `theme`.
    fn render(&self, sample: &Sample, theme: Theme, size: Size) -> Result<Vec<u8>, String>;
}

/// What [`generate`] does.
pub struct Options {
    pub sources: Sources,
    /// The page's directory, written with `index.html`, `manifest.json` and
    /// `img/`.
    pub out: PathBuf,
    /// The first is shown first.
    pub themes: Vec<Theme>,
    /// The ids to show; every language when empty.
    pub languages: Vec<String>,
    pub size: Size,
    /// A built-in language's name, by id; a WebAssembly one's is its
    /// extension's.
    pub label: fn(&str) -> String,
    /// The problems already known, which `--check` doesn't fail on.
    pub known: KnownProblems,
    /// Told what's being done, a line at a time: `registering blade`, `rust`.
    pub progress: fn(&str),
}

impl Options {
    /// Every language of the repository at `root`, in both themes, into
    /// `out`, with built-in languages called by their ids and the checked-in
    /// allowlist.
    pub fn new(root: &Path, out: impl Into<PathBuf>) -> Self {
        Self {
            sources: Sources::repository(root),
            out: out.into(),
            themes: Theme::ALL.to_vec(),
            languages: Vec::new(),
            size: SIZE,
            label: str::to_owned,
            known: KnownProblems::checked_in(),
            progress: |_| {},
        }
    }
}

/// The languages under `sources`, the `languages` named or every one, sorted
/// by id, with the images they'll have in `themes` and a
/// [`ProblemKind::NoSample`] problem for one without a sample. Nothing is
/// parsed or registered.
pub fn collect(
    sources: &Sources,
    languages: &[String],
    themes: &[Theme],
    label: fn(&str) -> String,
) -> Result<Manifest, String> {
    let native: BTreeSet<&str> = fe_syntax::language_names().collect();
    let wasm = sources.wasm_languages()?;
    let mut ids: BTreeSet<String> = native.iter().map(|id| (*id).to_owned()).collect();
    ids.extend(wasm.iter().cloned());
    for name in languages {
        if !ids.contains(name) {
            let all: Vec<&str> = ids.iter().map(String::as_str).collect();
            return Err(format!(
                "no language {name:?}; the languages are {}",
                all.join(", ")
            ));
        }
    }
    let mut entries = Vec::new();
    for id in ids {
        if !languages.is_empty() && !languages.contains(&id) {
            continue;
        }
        let kind = match native.contains(id.as_str()) {
            true => Kind::Native,
            false => Kind::Wasm,
        };
        let extension = match wasm.contains(&id) {
            true => Some(sources.extension(&id)?),
            false => None,
        };
        let sample = sources.sample(&id, kind, extension.as_ref());
        let mut extensions = Vec::new();
        let mut file_names = Vec::new();
        if let Some(extension) = &extension {
            extensions.clone_from(&extension.grammar.extensions);
            file_names.clone_from(&extension.grammar.file_names);
        } else if let Some(first) =
            fe_syntax::language_by_name(&id).and_then(|l| l.first_extension())
        {
            extensions.push(first.to_owned());
        }
        let name = match (kind, &extension) {
            (Kind::Wasm, Some(extension)) => extension.name(),
            _ => label(&id),
        };
        let mut problems = Vec::new();
        if sample.is_none() {
            problems.push(Problem::new(ProblemKind::NoSample, "no sample found"));
        }
        let images = match sample {
            Some(_) => (themes.iter())
                .map(|theme| (*theme, image_name(&id, *theme)))
                .collect(),
            None => BTreeMap::new(),
        };
        entries.push(Entry {
            name,
            kind,
            extensions,
            file_names,
            packs: (extension.as_ref()).map_or_else(Vec::new, |e| e.grammar.packs.clone()),
            license: extension.as_ref().map(|e| e.license().to_owned()),
            source: extension.as_ref().and_then(|e| e.source.url()),
            sample: sample.map(|path| sources.relative(&path)),
            images,
            problems,
            id,
        });
    }
    Ok(Manifest {
        schema: SCHEMA,
        themes: themes.to_vec(),
        languages: entries,
    })
}

/// `img/<id>.<theme>.png`.
pub fn image_name(id: &str, theme: Theme) -> String {
    format!("img/{id}.{}.png", theme.name())
}

/// Collects the languages, registers the WebAssembly ones whose modules are
/// built, finds each sample's problems, renders each sample in each theme,
/// and writes the page into `options.out`. Returns what `manifest.json` holds.
///
/// A language whose module isn't built, or whose render fails, is still
/// listed, with the problem; only a bad `--lang`, an unreadable extension
/// manifest or a file that can't be written fails.
pub fn generate(renderer: &dyn Renderer, options: &Options) -> Result<Manifest, String> {
    let mut manifest = collect(
        &options.sources,
        &options.languages,
        &options.themes,
        options.label,
    )?;
    // Big modules compile slowly while others build; what's checked is what
    // they highlight, not how fast they load.
    fe_syntax::set_grammar_deadlines(fe_syntax::GrammarDeadlines {
        load: Duration::from_secs(120),
        ..fe_syntax::GrammarDeadlines::DEFAULT
    });
    let registered = register_wasm(&options.sources, &manifest, options.progress);
    let img = options.out.join("img");
    fs::create_dir_all(&img).map_err(|error| format!("{}: {error}", img.display()))?;
    for entry in &mut manifest.languages {
        let Some(sample) = &entry.sample else {
            continue;
        };
        (options.progress)(&entry.id);
        let path = options.sources.root.join(sample);
        let text = fs::read_to_string(&path).map_err(|error| format!("{sample}: {error}"))?;
        match registered.get(&entry.id) {
            Some(Err(problem)) => entry.problems.push(problem.clone()),
            _ => match fe_syntax::language_by_name(&entry.id) {
                Some(language) => entry.problems.extend(problems::check(language, &text)),
                None => entry.problems.push(Problem::new(
                    ProblemKind::NotLoaded,
                    "not a language of this build",
                )),
            },
        }
        let sample = Sample {
            id: entry.id.clone(),
            path,
            text,
        };
        for theme in &options.themes {
            match renderer.render(&sample, *theme, options.size) {
                Ok(png) => {
                    let file = options.out.join(image_name(&entry.id, *theme));
                    fs::write(&file, png)
                        .map_err(|error| format!("{}: {error}", file.display()))?;
                }
                Err(error) => {
                    entry.images.remove(theme);
                    entry.problems.push(Problem::new(
                        ProblemKind::NotRendered,
                        format!("{}: {error}", theme.name()),
                    ));
                }
            }
        }
    }
    options.known.apply(&mut manifest);
    write(&options.out, &manifest)?;
    Ok(manifest)
}

/// Writes `index.html` and `manifest.json` into `out`.
pub fn write(out: &Path, manifest: &Manifest) -> Result<(), String> {
    for (name, text) in [
        ("index.html", render_index(manifest)),
        ("manifest.json", manifest.to_json()),
    ] {
        let file = out.join(name);
        fs::write(&file, text).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    Ok(())
}

/// Registers each WebAssembly language of `manifest` that has a sample, and
/// the languages their samples inject (`parity_needs`), as the app registers
/// an extension's: under its id. What became of each of `manifest`'s, by id:
/// a language already known (registered before) counts as registered.
fn register_wasm(
    sources: &Sources,
    manifest: &Manifest,
    progress: fn(&str),
) -> BTreeMap<String, Result<(), Problem>> {
    let shown: Vec<&str> = (manifest.languages.iter())
        .filter(|entry| entry.kind == Kind::Wasm && entry.sample.is_some())
        .map(|entry| entry.id.as_str())
        .collect();
    let mut needed: BTreeSet<String> = BTreeSet::new();
    for id in &shown {
        if let Ok(extension) = sources.extension(id) {
            needed.extend(extension.source.parity_needs.iter().cloned());
        }
    }
    let mut results = BTreeMap::new();
    for id in shown.iter().copied().map(str::to_owned).chain(needed) {
        if results.contains_key(&id) || fe_syntax::language_by_name(&id).is_some() {
            results.entry(id).or_insert(Ok(()));
            continue;
        }
        progress(&format!("registering {id}"));
        let result = (sources.extension(&id))
            .map_err(|error| Problem::new(ProblemKind::NotLoaded, error))
            .and_then(|extension| {
                let spec = extension.spec(&sources.grammars.join(&id), &sources.modules);
                if !spec.wasm.is_file() {
                    return Err(Problem::new(
                        ProblemKind::NoModule,
                        format!(
                            "{} isn't built: scripts/build-grammar-wasm.sh {id}",
                            spec.wasm.display()
                        ),
                    ));
                }
                fe_syntax::register_language(&spec)
                    .map(|_| ())
                    .map_err(|error| Problem::new(ProblemKind::NotLoaded, error.to_string()))
            });
        results.insert(id, result);
    }
    results
}
