//! Updating installed grammars from the index ([`Updater`]), with fake
//! fetches.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use fe_registry::grammars::Language;
use futures::executor::block_on;
use gpui::TestAppContext;

use crate::grammar_install::{FetchFile, Updater, install_entry};
use crate::grammar_install_index_tests::{
    TEMPLATE, catalog, engine, entries, entry, fetcher, fixture_files, served,
};
use crate::grammar_registry::{Catalog, Policy};

type Files = Vec<(String, Vec<u8>)>;

/// `language`'s files and entry, with `injections` as its injections query.
fn version(language: &str, injections: &str) -> (Files, Language) {
    let files = fixture_files(language, injections);
    let entry = entry(language, &files, &[language], &[], engine());
    (files, entry)
}

/// Installs `language` with `injections` under `extensions`.
fn install(language: &str, injections: &str, extensions: &Path) -> PathBuf {
    let (files, entry) = version(language, injections);
    let catalog = catalog(vec![(language, entry)]);
    let (fetch, _) = fetcher(served(&catalog, language, &files));
    block_on(install_entry(
        &catalog, TEMPLATE, language, extensions, &fetch,
    ))
    .unwrap()
}

/// An updater of `extensions` served `served`, and the URLs it asks for.
fn updater(
    extensions: &Path,
    served: HashMap<String, Vec<u8>>,
) -> (Updater, Arc<Mutex<Vec<String>>>) {
    let (fetch, asked): (FetchFile, _) = fetcher(served);
    let updater = Updater::new(extensions.to_owned(), TEMPLATE.to_owned(), fetch);
    (updater, asked)
}

fn update(updater: &Updater, catalog: &Catalog, policy: Policy, cx: &mut TestAppContext) {
    cx.update(|cx| updater.update(catalog.clone(), policy, cx));
    cx.run_until_parked();
}

fn assert_installed(dir: &Path, files: &Files) {
    for (name, bytes) in files {
        assert_eq!(&fs::read(dir.join(name)).unwrap(), bytes, "{name}");
    }
    assert_eq!(entries(dir).len(), files.len(), "{:?}", entries(dir));
}

#[gpui::test]
fn a_stale_installed_grammar_is_updated_from_the_index(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let extensions = state.path().join("extensions");
    let dir = install("jsonupd", "; old\n", &extensions);

    // The cached catalog, then a refreshed one with other files again.
    for injections in ["; cached\n", "; fresh\n"] {
        let (files, entry) = version("jsonupd", injections);
        let catalog = catalog(vec![("jsonupd", entry)]);
        let (updater, asked) = updater(&extensions, served(&catalog, "jsonupd", &files));
        update(&updater, &catalog, Policy::Refresh, cx);
        assert_installed(&dir, &files);
        assert_eq!(asked.lock().unwrap().len(), files.len());
    }

    // A file missing, or one more, with every other as the entry has it.
    let (files, entry) = version("jsonupd", "; fresh\n");
    let catalog = catalog(vec![("jsonupd", entry)]);
    let (updater, _) = updater(&extensions, served(&catalog, "jsonupd", &files));
    fs::remove_file(dir.join("LICENSE")).unwrap();
    update(&updater, &catalog, Policy::Refresh, cx);
    assert_installed(&dir, &files);
    fs::write(dir.join("NOTICE"), "extra").unwrap();
    update(&updater, &catalog, Policy::Refresh, cx);
    assert_installed(&dir, &files);
    // A hidden one too, such as Finder's.
    fs::write(dir.join(".DS_Store"), "extra").unwrap();
    update(&updater, &catalog, Policy::Refresh, cx);
    assert_installed(&dir, &files);
    assert_eq!(entries(&extensions), ["tenmoku.grammar_jsonupd"]);
}

#[gpui::test]
fn up_to_date_missing_and_off_are_left_alone(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let extensions = state.path().join("extensions");
    let current = install("jsoncur", "; none\n", &extensions);
    let stale = install("jsonoff", "; old\n", &extensions);
    let unlisted = install("jsongone", "; old\n", &extensions);
    let (current_files, current_entry) = version("jsoncur", "; none\n");
    let (files, stale_entry) = version("jsonoff", "; new\n");
    let (_, absent) = version("jsonabsent", "; none\n");
    let listed = catalog(vec![
        ("jsoncur", current_entry),
        ("jsonoff", stale_entry),
        ("jsonabsent", absent),
    ]);

    // Off: not even the stale one.
    let (off, asked) = updater(&extensions, served(&listed, "jsonoff", &files));
    update(&off, &listed, Policy::Off, cx);
    assert_eq!(asked.lock().unwrap().len(), 0);
    assert_installed(&stale, &fixture_files("jsonoff", "; old\n"));

    // A failure: asked once, the old files kept, and not tried again.
    let (failing, asked) = updater(&extensions, HashMap::new());
    for _ in 0..2 {
        update(&failing, &listed, Policy::Refresh, cx);
    }
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("jsonoff"), "{asked:?}");
    assert_installed(&stale, &fixture_files("jsonoff", "; old\n"));
    assert_installed(&unlisted, &fixture_files("jsongone", "; old\n"));
    assert_eq!(
        fs::read(current.join("injections.scm")).unwrap(),
        current_files
            .iter()
            .find(|(name, _)| name == "injections.scm")
            .unwrap()
            .1
    );
    assert_eq!(
        entries(&extensions),
        [
            "tenmoku.grammar_jsoncur",
            "tenmoku.grammar_jsongone",
            "tenmoku.grammar_jsonoff"
        ]
    );
}

#[gpui::test]
fn a_failed_language_is_not_tried_again_for_a_newer_entry(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let extensions = state.path().join("extensions");
    let dir = install("jsonrefused", "; old\n", &extensions);
    let (updater, asked) = {
        let (files, entry) = version("jsonrefused", "; new\n");
        let catalog = catalog(vec![("jsonrefused", entry)]);
        updater(&extensions, served(&catalog, "jsonrefused", &files))
    };

    // An entry the install refuses, for its file name.
    let mut refused = fixture_files("jsonrefused", "; cached\n");
    refused.push(("build.rs".into(), b"x".to_vec()));
    refused.sort_by(|a, b| a.0.cmp(&b.0));
    let refused = entry("jsonrefused", &refused, &["jsonrefused"], &[], engine());
    update(
        &updater,
        &catalog(vec![("jsonrefused", refused)]),
        Policy::Refresh,
        cx,
    );
    // Then another entry, which would install: the language isn't tried.
    let (_, newer) = version("jsonrefused", "; new\n");
    update(
        &updater,
        &catalog(vec![("jsonrefused", newer)]),
        Policy::Refresh,
        cx,
    );

    assert_eq!(asked.lock().unwrap().len(), 0);
    assert_installed(&dir, &fixture_files("jsonrefused", "; old\n"));
}
