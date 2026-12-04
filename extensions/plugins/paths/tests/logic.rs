// SPDX-License-Identifier: Apache-2.0

//! Reading paths in string literals, natively: `paths_core` has no host, so these run under
//! `cargo test` here (`cargo test --manifest-path extensions/plugins/paths/Cargo.toml`) and in the
//! workspace's own test run, which declares this file from
//! `crates/fe-workbench/tests/first_party_paths.rs`.

#[path = "../src/paths_core.rs"]
// The workspace lints unreachable `pub`; not all of the core is used here.
#[allow(dead_code, unreachable_pub)]
pub(crate) mod paths_core;

use std::collections::BTreeMap;

use paths_core::{
    Files, Found, MAX_ENTRIES, complete, definition, literal_at, literals, resolve, separated,
    size, sizes,
};

/// Files by guest path, with their sizes; their folders are implied.
pub(crate) struct Fake(pub(crate) BTreeMap<&'static str, u64>);

impl Files for Fake {
    fn stat(&self, path: &str) -> Option<Found> {
        if let Some(&size) = self.0.get(path) {
            return Some(Found::File { size });
        }
        let folder = format!("{}/", path.trim_end_matches('/'));
        (self.0.keys().any(|file| file.starts_with(&folder))).then_some(Found::Folder)
    }

    fn list(&self, path: &str) -> Vec<(String, bool)> {
        let folder = format!("{}/", path.trim_end_matches('/'));
        let mut names: Vec<(String, bool)> = (self.0.keys())
            .filter_map(|file| file.strip_prefix(&folder))
            .map(|rest| match rest.split_once('/') {
                Some((name, _)) => (name.to_owned(), true),
                None => (rest.to_owned(), false),
            })
            .collect();
        names.dedup();
        names
    }

    fn link(&self, _: &str) -> Option<String> {
        None
    }
}

/// Files, and `at`, a link written as `target` to the folder `to`.
struct Linked {
    files: Fake,
    at: &'static str,
    target: &'static str,
    to: &'static str,
}

impl Linked {
    fn followed(&self, path: &str) -> String {
        path.replacen(self.at, self.to, 1)
    }
}

impl Files for Linked {
    fn stat(&self, path: &str) -> Option<Found> {
        self.files.stat(&self.followed(path))
    }

    fn list(&self, path: &str) -> Vec<(String, bool)> {
        self.files.list(&self.followed(path))
    }

    fn link(&self, path: &str) -> Option<String> {
        (path == self.at).then(|| self.target.to_owned())
    }
}

fn files() -> Fake {
    Fake(BTreeMap::from([
        ("/w/src/.hidden", 1),
        ("/w/src/main.rs", 10),
        ("/w/src/my-file.txt", 2048),
        ("/w/src/sub/a.rs", 3),
        ("/w/README.md", 5),
    ]))
}

const FILE: &str = "/w/src/main.rs";

/// The contents of `line`'s literals.
fn contents<'a>(line: &'a str, language: &str) -> Vec<&'a str> {
    (literals(line, language).into_iter())
        .map(|literal| &line[literal.contents])
        .collect()
}

#[test]
fn literals_skip_characters_and_escaped_quotes() {
    assert_eq!(contents(r#"a("x\"y", "z")"#, "rust"), [r#"x\"y"#, "z"]);
    // A quote written as a character opens nothing, and a lifetime neither.
    assert_eq!(contents(r#"f::<'a>('"', '\'', "./a")"#, "rust"), ["./a"]);
    assert_eq!(contents(r#"a('./b', `./c`)"#, "javascript"), ["./b", "./c"]);
    let open = literals(r#"open("./su"#, "rust");
    assert_eq!(open[0].end, None);
    assert_eq!(literal_at("x\r\n\"./a\"\r\n", 7, "rust"), Some(4..7));
    assert_eq!(literal_at("\"./a\" + b", 8, "rust"), None);
}

#[test]
fn backslashes_separate_only_where_they_can() {
    assert_eq!(separated(r"a\\b/c").as_deref(), Some("a/b/c"));
    assert_eq!(separated(r".\a\\b").as_deref(), Some("./a/b"));
    assert_eq!(separated(r"..\a").as_deref(), Some("../a"));
    assert_eq!(separated(r"C:\work\a").as_deref(), Some("C:/work/a"));
    assert_eq!(separated(r"line\n"), None);
    assert_eq!(separated("https://example.com/a"), None);
}

#[test]
fn paths_resolve_against_the_files_folder() {
    let files = Fake(BTreeMap::from([("/w/src/main.rs", 1), ("/C:/w/a.rs", 1)]));
    let go = |file, path| resolve(&files, file, path);
    let found = |path: &str| Some(path.to_owned());
    assert_eq!(go(FILE, "./sub/a.rs"), found("/w/src/sub/a.rs"));
    assert_eq!(go(FILE, "../README.md"), found("/w/README.md"));
    assert_eq!(go(FILE, "../../.."), None);
    assert_eq!(go(FILE, "/etc/passwd"), None);
    assert_eq!(go("/C:/w/a.rs", r"c:/x/y"), found("/C:/x/y"));
    assert_eq!(go("/C:/w/a.rs", "../.."), None);
    assert_eq!(go("/C:/w/a.rs", ".."), found("/C:"));
}

#[test]
fn parent_folders_are_the_filesystems() {
    let mut fake = files();
    fake.0.extend([
        ("/w/real/nested/n", 1),
        ("/w/real/target", 77),
        ("/w/src/target", 5),
    ]);
    let linked = Linked {
        files: fake,
        at: "/w/src/link",
        target: "../real/nested",
        to: "/w/real/nested",
    };
    // Through the link, `..` is the folder holding what it leads to.
    let text = r#"a("./link/../target")"#;
    assert_eq!(
        definition(&linked, FILE, text, 4, "rust").as_deref(),
        Some("/w/real/target")
    );
    let found = sizes(&linked, FILE, text, 0..text.len(), "rust");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].size, 77);
    let typed = r#"a("link/../tar"#;
    let (entries, _) = complete(&linked, FILE, typed, typed.len(), "rust");
    let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(paths, ["/w/real/nested", "/w/real/target"]);
    // After a missing folder, or a file, `..` leads nowhere.
    for folder in ["missing", "main.rs"] {
        let text = format!(r#"a("./{folder}/../target")"#);
        assert_eq!(definition(&linked, FILE, &text, 4, "rust"), None);
        assert_eq!(sizes(&linked, FILE, &text, 0..text.len(), "rust"), []);
        let typed = format!(r#"a("./{folder}/../tar"#);
        assert_eq!(complete(&linked, FILE, &typed, typed.len(), "rust").0, []);
    }
}

#[test]
fn a_links_target_keeps_its_spelling() {
    // `real\name` is one folder's name, except on a Windows path, where it is two.
    let linked = |root: &str, target, to: &str| {
        let path = |rest: &str| -> &'static str { Box::leak(format!("{root}{rest}").into()) };
        Linked {
            files: Fake(BTreeMap::from([
                (path("/src/main.rs"), 1),
                (path(r"/real\name/nested/n"), 1),
                (path(r"/real\name/target"), 7),
                (path("/real/name/nested/n"), 1),
                (path("/real/name/target"), 9),
            ])),
            at: path("/src/link"),
            target,
            to: path(to),
        }
    };
    let unix = linked("/w", r"../real\name/nested", r"/real\name/nested");
    let windows = linked("/C:/w", r"..\real\name\nested", "/real/name/nested");
    for (files, root, folder, bytes) in [
        (unix, "/w", r"/w/real\name", 7),
        (windows, "/C:/w", "/C:/w/real/name", 9),
    ] {
        let file = format!("{root}/src/main.rs");
        let target = format!("{folder}/target");
        let text = r#"a("./link/../target")"#;
        assert_eq!(
            definition(&files, &file, text, 4, "rust"),
            Some(target.clone())
        );
        let found = sizes(&files, &file, text, 0..text.len(), "rust");
        assert_eq!(found.len(), 1);
        assert_eq!((&found[0].path, found[0].size), (&target, bytes));
        let typed = r#"a("./link/../"#;
        let (entries, _) = complete(&files, &file, typed, typed.len(), "rust");
        let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(paths, [format!("{folder}/nested"), target]);
    }
}

#[test]
fn raw_literals_end_at_their_quote() {
    let line = r#"let a = r".\sub\"; let b = "./other.rs";"#;
    assert_eq!(contents(line, "rust"), [r".\sub\", "./other.rs"]);
    let line = r###"(br#"a"\"#, "b", var"c\"d")"###;
    assert_eq!(contents(line, "rust"), [r#"a"\"#, "b", r#"c\"d"#]);
    assert_eq!(contents(r#"a(`x\`, "y")"#, "go"), [r"x\", "y"]);
    assert_eq!(contents(r#"a(`x\`y`)"#, "javascript"), [r"x\`y"]);
    assert_eq!(contents(r#"a = ['x\', "y"]"#, "toml"), [r"x\", "y"]);
    assert_eq!(contents(r#"(@"x\", "y")"#, "csharp"), [r"x\", "y"]);
    assert_eq!(contents(r#"(R"-(x\)-", "y")"#, "cpp"), [r"x\", "y"]);
    // The literal after a raw Windows folder is still read.
    let text = r#"f(r".\sub\", r"./my-file.txt")"#;
    let found = sizes(&files(), FILE, text, 0..text.len(), "rust");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].offset, text.len() - 1);
}

#[test]
fn a_long_folder_is_cut_by_what_is_typed() {
    let mut fake = files();
    fake.0.extend((0..MAX_ENTRIES + 5).map(|n| {
        let name: &'static str = Box::leak(format!("/w/many/a{n:04}.txt").into_boxed_str());
        (name, 1)
    }));
    fake.0.insert("/w/many/ztarget.txt", 1);
    let offered = |typed: &str| {
        let text = format!(r#"a("../many/{typed}"#);
        let (entries, more) = complete(&fake, FILE, &text, text.len(), "rust");
        assert!(more);
        assert_eq!(entries.len(), MAX_ENTRIES);
        entries.iter().any(|entry| entry.name == "ztarget.txt")
    };
    assert!(!offered(""));
    assert!(offered("ztarget"));
    assert!(offered("ZTG"));
}

/// The names and insertions offered at the end of `text`.
fn offered(text: &str) -> Vec<(String, String)> {
    let (entries, more) = complete(&files(), FILE, text, text.len(), "rust");
    assert!(!more);
    (entries.into_iter())
        .map(|entry| (entry.name, entry.insert))
        .collect()
}

fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    (pairs.iter())
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

#[test]
fn completion_offers_folders_first_and_finishes_the_word() {
    assert_eq!(
        offered(r#"x("./"#),
        pairs(&[
            ("sub", "sub"),
            ("main.rs", "main.rs"),
            ("my-file.txt", "my-file.txt")
        ])
    );
    // The editor replaces the word `fi`, so the item inserts `file.txt`.
    assert_eq!(
        offered(r#"x("./my-fi"#),
        pairs(&[("my-file.txt", "file.txt")])
    );
    assert_eq!(offered(r#"x("./main."#), pairs(&[("main.rs", "rs")]));
    assert_eq!(offered(r#"x("./."#), pairs(&[(".hidden", "hidden")]));
    assert_eq!(offered(r#"x("sub/"#), pairs(&[("a.rs", "a.rs")]));
    // No separator, no literal, an absolute path: nothing.
    assert_eq!(offered(r#"x("sub"#), pairs(&[]));
    assert_eq!(offered("./"), pairs(&[]));
    assert_eq!(offered(r#"x("/"#), pairs(&[]));
}

#[test]
fn definition_and_sizes_name_files_only() {
    let text = "a(\"./my-file.txt\", \"./sub\", \"main.rs\", \"./none\")\n";
    let at = |needle: &str| text.find(needle).unwrap();
    let go = |offset| definition(&files(), FILE, text, offset, "rust");
    assert_eq!(go(at("my-")).as_deref(), Some("/w/src/my-file.txt"));
    assert_eq!(go(at("main")).as_deref(), Some("/w/src/main.rs"));
    assert_eq!(go(at("sub")), None);
    assert_eq!(go(at("none")), None);
    assert_eq!(go(0), None);
    // Only a literal written as a path is sized, past its closing quote.
    let found = sizes(&files(), FILE, text, 0..text.len(), "rust");
    let found: Vec<_> = (found.iter())
        .map(|found| (found.offset, found.size))
        .collect();
    assert_eq!(found, [(at("\", \"./sub") + 1, 2048)]);
    assert_eq!(sizes(&files(), FILE, text, 0..3, "rust"), []);
}

#[test]
fn sizes_read_in_units() {
    assert_eq!(size(812), "812 B");
    assert_eq!(size(1536), "1.5 KB");
    assert_eq!(size(1024 * 1024 - 1), "1.0 MB");
    assert_eq!(size(3 * 1024 * 1024), "3.0 MB");
}
