//! A first-party extension's WebAssembly grammar, from `target/grammar-wasm`,
//! which only `scripts/build-grammar-wasm.sh` builds.

use std::path::PathBuf;

use fe_syntax::{GrammarSpec, Language, register_language_reporting};

/// Read at run time: the shared target can keep a compile-time path to a
/// deleted snapshot.
fn repository() -> PathBuf {
    PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo")).join("../..")
}

/// The extension `language`'s module `wasm`, registered under its own name
/// with the extension's queries. Panics if its indents query doesn't load.
pub(crate) fn load(language: &str, wasm: &str) -> &'static Language {
    let dir = repository().join("extensions/grammars").join(language);
    let wasm = repository().join("target/grammar-wasm").join(wasm);
    assert!(
        wasm.is_file(),
        "{} doesn't exist: build it with scripts/build-grammar-wasm.sh {language}",
        wasm.display()
    );
    let manifest = std::fs::read_to_string(dir.join("extension.toml")).unwrap();
    let spec = GrammarSpec {
        language: language.to_owned(),
        wasm,
        highlights: Some(dir.join("highlights.scm")),
        injections: Some(dir.join("injections.scm")),
        indents: manifest
            .contains("indents = \"indents.scm\"")
            .then(|| dir.join("indents.scm")),
        earlier_patterns_win: manifest.contains("earlier_patterns_win = true"),
        ..GrammarSpec::default()
    };
    register_language_reporting(&spec, |error| panic!("{language}: {error}"))
        .unwrap_or_else(|error| panic!("{language}: {error}"))
}
