// SPDX-License-Identifier: Apache-2.0

//! What needs no host, natively: `cargo test --manifest-path extensions/plugins/ruff/Cargo.toml`.
//! The workspace's test run doesn't run these: the crate pulls in ruff's, which the workspace
//! doesn't depend on.

#[path = "../src/ruff_core.rs"]
#[allow(dead_code)]
mod ruff_core;

use std::path::{Path, PathBuf};

use ruff_core::{Edit, Formatted, Severity};

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(path)
}

fn defaults() -> ruff_workspace::Settings {
    ruff_core::resolve(None).unwrap().settings
}

#[test]
fn formats_as_ruff_and_tells_unchanged_from_changed() {
    let settings = defaults();
    let path = Some(Path::new("/nowhere/a.py"));
    assert_eq!(
        ruff_core::format("x = {  'a':1 }\n", path, &settings),
        Ok(Formatted::Changed("x = {\"a\": 1}\n".into()))
    );
    assert_eq!(
        ruff_core::format("x = {\"a\": 1}\n", path, &settings),
        Ok(Formatted::Unchanged)
    );
    let error = ruff_core::format("def f(:\n", path, &settings).unwrap_err();
    assert!(error.starts_with("ruff can't parse it"), "{error}");
    let notebook = Some(Path::new("/nowhere/a.ipynb"));
    assert_eq!(
        ruff_core::format("{}", notebook, &settings),
        Ok(Formatted::Skipped)
    );
}

#[test]
fn checks_with_byte_ranges_codes_and_fixes() {
    let settings = defaults();
    let text = "s = \"é\"\nimport os\n";
    let found = ruff_core::check(text, Some(Path::new("/nowhere/a.py")), &settings);
    let [unused] = found.as_slice() else {
        panic!("{found:?}")
    };
    assert_eq!(unused.code, "F401");
    assert_eq!(unused.severity, Severity::Warning);
    assert_eq!(&text[unused.start..unused.end], "os");
    assert_eq!(unused.message, "`os` imported but unused");
    assert_eq!(
        unused.fix,
        [Edit {
            start: 9,
            end: 19,
            text: String::new()
        }]
    );
    assert_eq!(ruff_core::line_column(text, unused.start), (2, 8));

    let broken = ruff_core::check("def f(:\n", None, &settings);
    assert!(!broken.is_empty());
    assert!(broken.iter().all(|found| found.severity == Severity::Error));
    assert!(broken.iter().all(|found| found.code == "invalid-syntax"));
}

#[test]
fn settings_come_from_the_closest_settings_file_and_its_extends() {
    let resolve = |path: &str| ruff_core::resolve(Some(&fixture(path))).unwrap();

    let cart = resolve("configured/src/shop/cart.py");
    assert_eq!(cart.files, [fixture("configured/pyproject.toml")]);
    assert_eq!(cart.settings.formatter.line_width.value(), 72);

    // legacy/ruff.toml extends the pyproject and overrides its line length.
    let old = resolve("configured/legacy/old.py");
    assert_eq!(
        old.files,
        [
            fixture("configured/legacy/ruff.toml"),
            fixture("configured/pyproject.toml")
        ]
    );
    assert_eq!(old.settings.formatter.line_width.value(), 100);

    let text = "import os\nx = lambda: 1\n";
    let codes = |path: &str| {
        let resolved = resolve(path);
        let found = ruff_core::check(text, Some(&fixture(path)), &resolved.settings);
        found
            .into_iter()
            .map(|found| found.code)
            .collect::<Vec<_>>()
    };
    assert_eq!(codes("configured/src/shop/cart.py"), ["I001", "F401"]);
    // `tests/*` ignores F401.
    assert_eq!(codes("configured/tests/test_x.py"), ["I001"]);
}

#[test]
fn a_bad_settings_file_is_an_error_naming_it() {
    let folder = std::env::temp_dir().join(format!("ruff-logic-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("ruff.toml"), "line-length = \"long\"\n").unwrap();
    let error = ruff_core::resolve(Some(&folder.join("a.py")))
        .err()
        .unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(error.contains("ruff.toml"), "{error}");
}

#[test]
fn the_edit_spans_only_the_lines_that_changed() {
    let old = "a = 1\nb=2\nc = 3\n";
    let new = "a = 1\nb = 2\nc = 3\n";
    assert_eq!(
        ruff_core::edit(old, new),
        Edit {
            start: 6,
            end: 10,
            text: "b = 2\n".into()
        }
    );
    // A last line gaining its newline.
    assert_eq!(
        ruff_core::edit("a\nb", "a\nb\n"),
        Edit {
            start: 2,
            end: 3,
            text: "b\n".into()
        }
    );
    // Lines removed.
    assert_eq!(
        ruff_core::edit("a\n\n\n\nb\n", "a\n\n\nb\n"),
        Edit {
            start: 4,
            end: 5,
            text: String::new()
        }
    );
}

#[test]
fn line_and_column_count_characters_and_every_line_ending() {
    let text = "é\r\nab\rc\n文字x";
    assert_eq!(ruff_core::line_column(text, 0), (1, 1));
    assert_eq!(ruff_core::line_column(text, 2), (1, 2));
    assert_eq!(ruff_core::line_column(text, 4), (2, 1));
    assert_eq!(ruff_core::line_column(text, 7), (3, 1));
    assert_eq!(ruff_core::line_column(text, 15), (4, 3));
}
