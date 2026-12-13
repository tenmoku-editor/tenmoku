// SPDX-License-Identifier: Apache-2.0

//! The plugin's format and check against native `ruff` of the same release, on the sample
//! projects in `fixtures/`: `default` (no settings file) and `configured` (a `pyproject.toml`
//! with rules, per-file ignores, format options and a force-excluded file, and a
//! `legacy/ruff.toml` extending it).
//! Each project is copied to a temporary folder first, so no settings file above it applies and
//! ruff writes nothing here.
//!
//! Skipped, with a note, when `ruff` isn't on `PATH` or isn't the release the crates are
//! (`ruff_core::RUFF_VERSION`): `uv tool install ruff==<version>` gives the right one.

#[path = "../src/ruff_core.rs"]
#[allow(dead_code)]
mod ruff_core;

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ruff_core::{Formatted, RUFF_VERSION};

/// Whether the `ruff` on `PATH` is this release; if not, says why the test is skipped.
fn native_ruff() -> bool {
    let out = match Command::new("ruff").arg("--version").output() {
        Ok(out) => out,
        Err(error) => {
            eprintln!("skipped: no ruff on PATH ({error})");
            return false;
        }
    };
    let version = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if version != format!("ruff {RUFF_VERSION}") {
        eprintln!("skipped: {version:?} on PATH, not ruff {RUFF_VERSION}");
        return false;
    }
    true
}

/// A copy of fixture project `name` in a new temporary folder, by its canonical path.
fn project(name: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let base = std::env::temp_dir().join(format!("ruff-parity-{}-{name}", std::process::id()));
    drop(fs::remove_dir_all(&base));
    copy(&from, &base);
    fs::canonicalize(&base).unwrap()
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The project's Python files, sorted.
fn python_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "py") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// `ruff format` of `text` as the file at `path`: the formatted text, or none for an error.
fn native_format(root: &Path, path: &Path, text: &str) -> Option<String> {
    let mut child = Command::new("ruff")
        .args(["format", "--no-cache", "--stdin-filename"])
        .arg(path)
        .arg("-")
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).unwrap())
}

/// A finding as both sides can spell it: file, code, message, start and end as line and column,
/// and the fix's edits as start, end and text.
type Spelt = (
    String,
    String,
    String,
    (usize, usize),
    (usize, usize),
    Vec<String>,
);

/// What `ruff check --output-format json` finds in the project's files.
fn native_check(root: &Path) -> BTreeSet<Spelt> {
    let out = Command::new("ruff")
        .args([
            "check",
            "--no-cache",
            "--exit-zero",
            "--output-format",
            "json",
            ".",
        ])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let found: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let at = |location: &serde_json::Value| {
        let n = |key: &str| location[key].as_u64().unwrap() as usize;
        (n("row"), n("column"))
    };
    (found.as_array().unwrap().iter())
        .map(|item| {
            let edits = item["fix"]["edits"].as_array().cloned().unwrap_or_default();
            let edits = edits.iter().map(|edit| {
                let text = edit["content"].as_str().unwrap_or_default();
                format!(
                    "{:?}-{:?} {text:?}",
                    at(&edit["location"]),
                    at(&edit["end_location"])
                )
            });
            (
                item["filename"].as_str().unwrap().to_owned(),
                item["code"].as_str().unwrap().to_owned(),
                item["message"].as_str().unwrap().to_owned(),
                at(&item["location"]),
                at(&item["end_location"]),
                edits.collect(),
            )
        })
        .collect()
}

/// What the plugin's check finds in the file at `path`, spelt as ruff's JSON spells it.
fn plugin_check(path: &Path) -> Vec<Spelt> {
    let text = fs::read_to_string(path).unwrap();
    let resolved = ruff_core::resolve(Some(path)).unwrap();
    let at = |offset| ruff_core::line_column(&text, offset);
    (ruff_core::check(&text, Some(path), &resolved.settings).into_iter())
        .map(|found| {
            let edits = found
                .fix
                .iter()
                .map(|edit| format!("{:?}-{:?} {:?}", at(edit.start), at(edit.end), edit.text));
            (
                path.to_str().unwrap().to_owned(),
                found.code,
                found.message,
                at(found.start),
                at(found.end),
                edits.collect(),
            )
        })
        .collect()
}

/// Compares on fixture project `name`, which excludes `excluded` of its files.
fn parity(name: &str, excluded: usize) {
    if !native_ruff() {
        return;
    }
    let root = project(name);
    let files = python_files(&root);
    assert!(files.len() >= 3, "{files:?}");

    let (mut changed, mut skipped) = (0, 0);
    for path in &files {
        let text = fs::read_to_string(path).unwrap();
        let resolved = ruff_core::resolve(Some(path)).unwrap();
        let ours = match ruff_core::format(&text, Some(path), &resolved.settings) {
            Ok(Formatted::Changed(formatted)) => {
                changed += 1;
                Some(formatted)
            }
            Ok(Formatted::Unchanged) => Some(text.clone()),
            // Excluded: `ruff format` gives the text back.
            Ok(Formatted::Skipped) => {
                skipped += 1;
                Some(text.clone())
            }
            Err(_) => None,
        };
        let theirs = native_format(&root, path, &text);
        assert_eq!(ours, theirs, "format of {path:?}");
    }
    assert!(changed >= 2, "the sample formats too little to compare");
    assert_eq!(skipped, excluded, "files skipped");

    let ours: BTreeSet<Spelt> = files.iter().flat_map(|path| plugin_check(path)).collect();
    let theirs = native_check(&root);
    assert!(
        theirs.len() >= 10,
        "the sample finds too little to compare: {theirs:?}"
    );
    let missing: Vec<_> = theirs.difference(&ours).collect();
    let extra: Vec<_> = ours.difference(&theirs).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "only native ruff found {missing:#?}\nonly the plugin found {extra:#?}"
    );
    drop(fs::remove_dir_all(&root));
}

#[test]
fn format_and_check_match_native_ruff_with_default_settings() {
    parity("default", 0);
}

#[test]
fn format_and_check_match_native_ruff_with_configured_settings() {
    parity("configured", 1);
}
