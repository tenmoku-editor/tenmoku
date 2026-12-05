//! Every first-party grammar's files get a glyph in the default icon set,
//! `tenmoku` ([`TintedIcons`]): a grammar added without its rows in
//! kiln-ui's `file_icons_tinted.rs` fails here.

use std::{fs, path::Path};

use fe_ui::{Icon, IconRef, IconSet as _, TintedIcons};

#[test]
fn every_grammar_manifest_extension_and_file_name_has_an_icon() {
    // Read at run time: a path compiled in can name a deleted snapshot.
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo");
    let grammars = Path::new(&manifest).join("../../extensions/grammars");
    let mut manifests: Vec<_> = (fs::read_dir(&grammars).unwrap())
        .map(|entry| entry.unwrap().path().join("extension.toml"))
        .filter(|path| path.is_file())
        .collect();
    manifests.sort();
    assert!(manifests.len() > 100, "{}", grammars.display());
    let mut blank = Vec::new();
    for path in &manifests {
        let text = fs::read_to_string(path).unwrap();
        let table: toml::Table = toml::from_str(&text).unwrap();
        let contributed = table
            .get("contributes")
            .and_then(|contributes| contributes.get("grammars"))
            .and_then(toml::Value::as_array);
        for grammar in contributed.into_iter().flatten() {
            let list = |key: &str| -> Vec<String> {
                (grammar.get(key).and_then(toml::Value::as_array))
                    .into_iter()
                    .flatten()
                    .map(|value| value.as_str().unwrap().to_owned())
                    .collect()
            };
            let files = (list("extensions").into_iter())
                .map(|extension| format!("x.{extension}"))
                .chain(list("file_names"));
            for file in files {
                let IconRef::Tinted(icon, tint) = TintedIcons.file(&file) else {
                    panic!("{file}: not tinted");
                };
                if icon == Icon::File || tint == "file_icon.default" {
                    blank.push(format!("{}: {file}", path.display()));
                }
            }
        }
    }
    assert!(blank.is_empty(), "no icon rows for: {blank:#?}");
}
