//! Helpers shared by the fe-syntax tests that register stand-in grammars:
//! the lock that keeps them one at a time, the crate directory and the
//! grammars' own samples, read at run time, and the stand-in registration.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use fe_syntax::{GrammarSpec, register_language, unregister_language};

/// One test at a time: they register and withdraw the same names.
pub(crate) fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The fe-syntax crate's directory.
pub(crate) fn manifest_dir() -> PathBuf {
    // Read at run time: a path compiled in can name a deleted snapshot.
    PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo"))
}

/// The text of `extensions/grammars/<path>`.
pub(crate) fn grammar_file(path: &str) -> String {
    let path = manifest_dir().join("../../extensions/grammars").join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Withdraws the languages named in `withdrawn`, as an earlier test may have
/// registered them, then registers stand-ins for `languages`, each with its
/// extensions, in order. The JSON fixture stands in for every grammar.
pub(crate) fn registered(withdrawn: &[&str], languages: &[(&str, &[&str])]) {
    for name in withdrawn {
        unregister_language(name);
    }
    let wasm = manifest_dir().join("tests/fixtures/tree-sitter-json.wasm");
    for (language, extensions) in languages {
        register_language(&GrammarSpec {
            language: (*language).into(),
            wasm: wasm.clone(),
            extensions: extensions.iter().map(|&e| e.into()).collect(),
            ..GrammarSpec::default()
        })
        .unwrap();
    }
}
