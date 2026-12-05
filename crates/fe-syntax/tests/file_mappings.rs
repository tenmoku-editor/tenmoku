//! Files given to grammars we ship by mappings alone: JSON Lines as JSON,
//! Objective-C++ (`.mm`) as Objective-C, and the path rules that give a Helm
//! chart's templates and SSH's config files to those languages while they
//! are registered. The JSON fixture stands in for every registered grammar.

#![cfg(all(feature = "json", feature = "yaml", feature = "gitconfig"))]

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fe_buffer::Buffer;
use fe_syntax::{
    GrammarSpec, Syntax, fence_language, language_by_name, language_name_for_path,
    register_language, unregister_language,
};

fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn crate_dir() -> PathBuf {
    // Read at run time: a path compiled in can name a deleted snapshot.
    PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo"))
}

/// Registers stand-ins for `languages`, each with its extensions.
fn registered(languages: &[(&str, &[&str])]) {
    let wasm = crate_dir().join("tests/fixtures/tree-sitter-json.wasm");
    for (language, extensions) in languages {
        unregister_language(language);
        register_language(&GrammarSpec {
            language: (*language).into(),
            wasm: wasm.clone(),
            extensions: extensions.iter().map(|&e| e.into()).collect(),
            ..GrammarSpec::default()
        })
        .unwrap();
    }
}

fn language(path: &str) -> Option<&'static str> {
    language_name_for_path(Path::new(path))
}

#[test]
fn json_lines_files_are_json() {
    for path in ["a.jsonl", "A.NDJSON", "logs/events.ndjson"] {
        assert_eq!(language(path), Some("json"), "{path}");
    }
    let text = "{\"a\": 1}\n{\"b\": [true, null]}\n{\"c\": {\"d\": \"e\"}}\n";
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(language_by_name("json").unwrap(), &buffer.snapshot());
    syntax.finish(syntax.parse_job().run());
    let root = syntax.tree().unwrap().root_node();
    assert!(!root.has_error(), "JSON Lines parse: {}", root.to_sexp());
    for fence in ["jsonl", "ndjson", "jsonlines", "JSONL"] {
        assert_eq!(
            fence_language(fence).map(|language| language.name()),
            Some("json"),
            "```{fence}"
        );
    }
}

/// The extensions `extensions/grammars/<dir>/extension.toml` claims: its
/// one-line `extensions = [...]`.
fn manifest_extensions(dir: &str) -> Vec<String> {
    let manifest = crate_dir()
        .join("../../extensions/grammars")
        .join(dir)
        .join("extension.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("extensions = "))
        .unwrap_or_else(|| panic!("{} claims no extensions", manifest.display()));
    line.trim_matches(['[', ']'])
        .split(',')
        .map(|item| item.trim().trim_matches('"').to_owned())
        .filter(|item| !item.is_empty())
        .collect()
}

#[test]
fn mm_files_are_objc_once_registered() {
    let _lock = lock();
    unregister_language("objc");
    assert_eq!(language("Sources/View.mm"), None);
    let extensions = manifest_extensions("objc");
    let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
    assert!(extensions.contains(&"mm"), "objc claims {extensions:?}");
    registered(&[("objc", &extensions)]);
    assert_eq!(language("Sources/View.mm"), Some("objc"));
    assert_eq!(language("x.MM"), Some("objc"));
    assert_eq!(language("x.m"), Some("objc"));
    unregister_language("objc");
}

#[test]
fn path_rules_reach_registered_languages() {
    let _lock = lock();
    registered(&[("helm", &[]), ("ssh_config", &[])]);
    for (path, want) in [
        ("chart/templates/deploy.yaml", Some("helm")),
        ("chart/templates/svc.yml", Some("helm")),
        ("chart/templates/_helpers.tpl", Some("helm")),
        ("chart/Templates/Deploy.YAML", Some("helm")),
        ("/home/u/.ssh/config", Some("ssh_config")),
        ("/etc/ssh/ssh_config.d/10-x.conf", Some("ssh_config")),
        ("chart/values.yaml", Some("yaml")),
        ("templates/nested/x.yaml", Some("yaml")),
        ("chart/templates/notes.txt", None),
        ("/home/u/.ssh/known_hosts", None),
        (".git/config", Some("gitconfig")),
    ] {
        assert_eq!(language(path), want, "{path} with Helm and SSH config");
    }
    unregister_language("helm");
    unregister_language("ssh_config");
    for (path, want) in [
        ("templates/deploy.yaml", Some("yaml")),
        ("chart/templates/svc.yml", Some("yaml")),
        ("chart/templates/_helpers.tpl", None),
        (".ssh/config", None),
        ("/etc/ssh/ssh_config.d/10-x.conf", None),
        (".git/config", Some("gitconfig")),
    ] {
        assert_eq!(language(path), want, "{path} without them");
    }
}
