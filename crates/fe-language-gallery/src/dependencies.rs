//! The WebAssembly grammars the samples need, registered as the app registers
//! an extension's, under their ids: each sample's own, and those its code
//! injects, a grammar's `parity_needs` and theirs in turn, and a Markdown
//! sample's fences.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use crate::{Kind, Manifest, Problem, ProblemKind, Sources, is_built_in, problems};

/// What became of one card's grammars.
pub(crate) struct Needs {
    /// The card's own language.
    pub(crate) own: Result<(), Problem>,
    /// A problem for each language its sample injects that didn't register,
    /// which its highlights alone don't show.
    pub(crate) missing: Vec<Problem>,
}

impl Default for Needs {
    fn default() -> Self {
        Self {
            own: Ok(()),
            missing: Vec::new(),
        }
    }
}

/// Registers what each card of `manifest` with a sample needs, by card id.
pub(crate) fn register(
    sources: &Sources,
    manifest: &Manifest,
    progress: fn(&str),
) -> Result<BTreeMap<String, Needs>, String> {
    let wasm = sources.wasm_languages()?;
    let mut done = BTreeMap::new();
    let mut register = |id: &str| -> Result<(), Problem> {
        (done.entry(id.to_owned()))
            .or_insert_with(|| register_one(sources, id, progress))
            .clone()
    };
    let parity_needs = |id: &str| match sources.extension(id) {
        Ok(extension) => extension.source.parity_needs,
        // Registering it reports a manifest that can't be read.
        Err(_) => Vec::new(),
    };
    let mut cards = BTreeMap::new();
    for entry in &manifest.languages {
        let Some(sample) = &entry.sample else {
            continue;
        };
        let mut needs = Needs::default();
        let mut queue = Vec::new();
        // A built-in's sample is fe-syntax's, not the one its extension's
        // `parity_needs` describe.
        if entry.kind == Kind::Wasm {
            needs.own = register(&entry.id);
            queue = parity_needs(&entry.id);
        }
        if entry.id == "markdown" {
            let text = fs::read_to_string(sources.root.join(sample))
                .map_err(|error| format!("{sample}: {error}"))?;
            for name in problems::fence_names(&text) {
                queue.extend(fenced(sources, &wasm, &name));
            }
        }
        let mut seen = BTreeSet::from([entry.id.clone()]);
        while let Some(id) = queue.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Err(problem) = register(&id) {
                needs.missing.push(Problem::new(
                    problem.kind,
                    format!("{id}: {}", problem.detail),
                ));
            }
            if !is_built_in(&id) {
                queue.extend(parity_needs(&id));
            }
        }
        needs.missing.sort_by(|a, b| a.detail.cmp(&b.detail));
        cards.insert(entry.id.clone(), needs);
    }
    Ok(cards)
}

/// The WebAssembly grammar a fence called `name` injects, by its name or an
/// extension; none if a built-in language takes it.
fn fenced(sources: &Sources, wasm: &[String], name: &str) -> Option<String> {
    if fe_syntax::fence_language(name).is_some_and(|language| is_built_in(language.name())) {
        return None;
    }
    let by_name = wasm.iter().find(|id| id.eq_ignore_ascii_case(name));
    let by_extension = || {
        wasm.iter().find(|id| {
            sources.extension(id).is_ok_and(|extension| {
                (extension.grammar.extensions.iter()).any(|own| own.eq_ignore_ascii_case(name))
            })
        })
    };
    by_name.or_else(by_extension).cloned()
}

/// Registers `id` unless the build already has it.
fn register_one(sources: &Sources, id: &str, progress: fn(&str)) -> Result<(), Problem> {
    if fe_syntax::language_by_name(id).is_some() {
        return Ok(());
    }
    progress(&format!("registering {id}"));
    let extension = sources
        .extension(id)
        .map_err(|error| Problem::new(ProblemKind::NotLoaded, error))?;
    let spec = extension.spec(&sources.grammars.join(id), &sources.modules);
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
}
