//! Where the languages and their samples are: fe-syntax's sample
//! directories, and each WebAssembly grammar's directory with its
//! `extension.toml` and `grammar-source.toml`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::Kind;

/// The directories [`crate::collect`] reads.
#[derive(Clone, Debug)]
pub struct Sources {
    /// The repository, which a manifest's sample paths are relative to.
    pub root: PathBuf,
    /// The built-in languages' samples, `<id>.<extension>` (or `<id>` alone),
    /// searched in order: fe-syntax's golden samples, then its more
    /// languages' ones.
    pub native: Vec<PathBuf>,
    /// `extensions/grammars/`: a directory per WebAssembly language.
    pub grammars: PathBuf,
    /// The built modules, `target/grammar-wasm/`.
    pub modules: PathBuf,
}

impl Sources {
    /// The repository at `root`'s.
    pub fn repository(root: &Path) -> Self {
        let syntax = root.join("crates/fe-syntax/tests");
        Self {
            root: root.to_owned(),
            native: vec![syntax.join("golden"), syntax.join("more_languages_samples")],
            grammars: root.join("extensions/grammars"),
            modules: root.join("target/grammar-wasm"),
        }
    }

    /// The directories under [`Sources::grammars`] with an `extension.toml`.
    pub(crate) fn wasm_languages(&self) -> Result<Vec<String>, String> {
        let entries = fs::read_dir(&self.grammars)
            .map_err(|error| format!("{}: {error}", self.grammars.display()))?;
        let mut ids: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().join("extension.toml").is_file())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// `id`'s extension directory's manifests.
    pub(crate) fn extension(&self, id: &str) -> Result<Extension, String> {
        let dir = self.grammars.join(id);
        let manifest: Manifest = read_toml(&dir.join("extension.toml"))?;
        let source_file = dir.join("grammar-source.toml");
        let source = match source_file.is_file() {
            true => read_toml(&source_file)?,
            false => GrammarSource::default(),
        };
        let Manifest {
            name,
            license,
            contributes,
        } = manifest;
        let grammar = (contributes.grammars.into_iter())
            .find(|grammar| grammar.language == id)
            .ok_or_else(|| format!("{}/extension.toml has no grammar for {id}", dir.display()))?;
        Ok(Extension {
            name,
            license,
            grammar,
            source,
        })
    }

    /// The licence and source of the built-in `id`'s grammar, as the
    /// repository's `THIRD_PARTY.md` lists them.
    pub(crate) fn built_in_origin(
        &self,
        id: &str,
    ) -> Result<(Option<String>, Option<String>), String> {
        let file = self.root.join("THIRD_PARTY.md");
        let text =
            fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        // TSX is the other grammar of TypeScript's crate, and has its row.
        let feature = match id {
            "tsx" => "typescript",
            id => id,
        };
        Ok(origin_in(&text, feature).unwrap_or_default())
    }

    /// `id`'s sample: a built-in's from [`Sources::native`] first, a
    /// WebAssembly one's from its extension's `test/` first.
    pub(crate) fn sample(
        &self,
        id: &str,
        kind: Kind,
        extension: Option<&Extension>,
    ) -> Option<PathBuf> {
        let own = || {
            let first = extension.and_then(|e| e.grammar.extensions.first());
            own_sample(
                &self.grammars.join(id).join("test"),
                first.map(String::as_str),
            )
        };
        let native = || (self.native.iter()).find_map(|dir| native_sample(dir, id));
        match kind {
            Kind::Native => native().or_else(own),
            Kind::Wasm => own().or_else(native),
        }
    }

    /// `path` relative to [`Sources::root`], with `/` separators; whole if
    /// it's outside.
    pub(crate) fn relative(&self, path: &Path) -> String {
        let relative = path.strip_prefix(&self.root).unwrap_or(path);
        (relative.components())
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    }
}

/// The licence and source in the grammar table's row for `feature`:
/// `| Feature | Crate | Version | Upstream | License | Query |`.
fn origin_in(third_party: &str, feature: &str) -> Option<(Option<String>, Option<String>)> {
    let (_, table) = third_party.split_once("\n## Tree-sitter grammars and highlight queries")?;
    let table = table.split("\n## ").next()?;
    let cells = table.lines().find_map(|line| {
        let cells: Vec<&str> = line.strip_prefix('|')?.split('|').map(str::trim).collect();
        let listed = cells.first()?.split(',').any(|name| name.trim() == feature);
        listed.then_some(cells)
    })?;
    let &[_, krate, version, upstream, license, ..] = cells.as_slice() else {
        return None;
    };
    // Cells carry footnote marks and remarks: `tree-sitter-yaml`'s version is
    // `0.7.2, patched²`.
    let first = |cell: &str| {
        let cell = cell.split(',').next().unwrap_or_default();
        cell.trim_end_matches(|c: char| "⁰¹²³⁴⁵⁶⁷⁸⁹".contains(c))
            .to_owned()
    };
    // Ours, in this repository, is under its licence.
    let license = match first(license).as_str() {
        "ours" => env!("CARGO_PKG_LICENSE").to_owned(),
        license => license.to_owned(),
    };
    let upstream = first(upstream);
    // Our own grammar, "in this repository", has no page to link to.
    let source = upstream.starts_with("https://").then(|| {
        if let Some(commit) = version.strip_prefix("commit `") {
            let commit = commit.split('`').next().unwrap_or_default();
            format!("{upstream}/tree/{commit}")
        } else {
            format!(
                "https://crates.io/crates/{}/{}",
                first(krate),
                first(version)
            )
        }
    });
    Some((Some(license), source))
}

/// The sample named after `id` in `dir`, which isn't a golden file or an
/// outline or symbols one.
fn native_sample(dir: &Path, id: &str) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = (fs::read_dir(dir).ok()?)
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            !name.starts_with('.')
                && ![".golden", ".outline", ".symbols"]
                    .iter()
                    .any(|suffix| name.ends_with(suffix))
                && path.file_stem().is_some_and(|stem| stem == id)
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

/// The `sample.*` in `test`, not a golden file: `sample.<first>` if there's
/// one, else the first by name.
fn own_sample(test: &Path, first: Option<&str>) -> Option<PathBuf> {
    let mut names: Vec<String> = (fs::read_dir(test).ok()?)
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("sample.") && !name.ends_with(".golden"))
        .collect();
    names.sort();
    let preferred = first.map(|first| format!("sample.{first}"));
    let name = (names.iter())
        .find(|name| Some(*name) == preferred.as_ref())
        .or(names.first())?;
    Some(test.join(name))
}

fn read_toml<T: for<'de> Deserialize<'de>>(file: &Path) -> Result<T, String> {
    let text = fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    toml::from_str(&text).map_err(|error| format!("{}: {error}", file.display()))
}

/// What the gallery reads of an extension.
#[derive(Clone, Debug)]
pub(crate) struct Extension {
    name: String,
    license: String,
    pub(crate) grammar: Grammar,
    pub(crate) source: GrammarSource,
}

impl Extension {
    /// Its name without the trailing " syntax", as the registry's index
    /// shows it.
    pub(crate) fn name(&self) -> String {
        (self.name.strip_suffix(" syntax"))
            .unwrap_or(&self.name)
            .to_owned()
    }

    /// The grammar's own licence if it has one, else the extension's.
    pub(crate) fn license(&self) -> &str {
        self.grammar.license.as_deref().unwrap_or(&self.license)
    }

    /// The grammar as the app registers it, its module under `modules`.
    pub(crate) fn spec(&self, dir: &Path, modules: &Path) -> fe_syntax::GrammarSpec {
        let grammar = &self.grammar;
        fe_syntax::GrammarSpec {
            language: grammar.language.clone(),
            wasm: modules.join(&grammar.wasm),
            extensions: grammar.extensions.clone(),
            file_names: grammar.file_names.clone(),
            highlights: grammar.highlights.as_ref().map(|file| dir.join(file)),
            injections: grammar.injections.as_ref().map(|file| dir.join(file)),
            indents: grammar.indents.as_ref().map(|file| dir.join(file)),
            earlier_patterns_win: grammar.earlier_patterns_win,
            ..fe_syntax::GrammarSpec::default()
        }
    }
}

/// `extension.toml`, the keys the gallery reads.
#[derive(Deserialize)]
struct Manifest {
    name: String,
    license: String,
    contributes: Contributes,
}

#[derive(Deserialize)]
struct Contributes {
    #[serde(default)]
    grammars: Vec<Grammar>,
}

/// One of `[[contributes.grammars]]`.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Grammar {
    language: String,
    wasm: String,
    #[serde(default)]
    pub(crate) extensions: Vec<String>,
    #[serde(default)]
    pub(crate) file_names: Vec<String>,
    highlights: Option<String>,
    injections: Option<String>,
    /// Optional, as in the app.
    indents: Option<String>,
    #[serde(default)]
    earlier_patterns_win: bool,
    #[serde(default)]
    pub(crate) packs: Vec<String>,
    license: Option<String>,
}

/// `grammar-source.toml`, in either form: a repository at a commit, or a
/// crate at a version.
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct GrammarSource {
    git: Option<String>,
    rev: Option<String>,
    #[serde(rename = "crate")]
    krate: Option<String>,
    version: Option<String>,
    /// The other first-party languages its sample injects.
    #[serde(default)]
    pub(crate) parity_needs: Vec<String>,
}

impl GrammarSource {
    /// The repository's tree at the commit, or the crate's page.
    pub(crate) fn url(&self) -> Option<String> {
        if let Some(git) = &self.git {
            return Some(match &self.rev {
                Some(rev) => format!("{}/tree/{rev}", git.trim_end_matches('/')),
                None => git.clone(),
            });
        }
        let krate = self.krate.as_ref()?;
        Some(match &self.version {
            Some(version) => format!("https://crates.io/crates/{krate}/{version}"),
            None => format!("https://crates.io/crates/{krate}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::Sources;

    /// The grammar is registered with the queries its manifest names, its
    /// `indents.scm` included when it names one.
    #[test]
    fn spec_has_the_queries_the_manifest_names() {
        let root = tempfile::tempdir().unwrap();
        let sources = Sources::repository(root.path());
        let manifest = "id = \"tenmoku.grammar_x\"\nname = \"X syntax\"\nlicense = \"MIT\"\n\n\
                        [[contributes.grammars]]\nlanguage = \"x\"\nwasm = \"tree-sitter-x.wasm\"\n\
                        highlights = \"highlights.scm\"\ninjections = \"injections.scm\"\n";
        let dir = sources.grammars.join("x");
        fs::create_dir_all(&dir).unwrap();
        for (indents, expected) in [
            ("", None),
            ("indents = \"indents.scm\"\n", Some("indents.scm")),
        ] {
            fs::write(dir.join("extension.toml"), format!("{manifest}{indents}")).unwrap();
            let extension = sources.extension("x").unwrap();
            let spec = extension.spec(&dir, &sources.modules);
            assert_eq!(spec.wasm, sources.modules.join("tree-sitter-x.wasm"));
            assert_eq!(spec.highlights, Some(dir.join("highlights.scm")));
            assert_eq!(spec.injections, Some(dir.join("injections.scm")));
            assert_eq!(spec.indents, expected.map(|file| dir.join(file)));
        }
    }
}
