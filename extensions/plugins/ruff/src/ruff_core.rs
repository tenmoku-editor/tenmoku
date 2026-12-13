// SPDX-License-Identifier: Apache-2.0

//! Ruff on one buffer, with no host: the settings ruff's CLI would use for a file, its format and
//! its check. The plugin calls this from wasm; `tests/` call it natively, and compare it with
//! native `ruff`.
//!
//! It follows `ruff format --stdin-filename` and `ruff check --stdin-filename`
//! (`ruff/src/resolve.rs`, `commands/format.rs` and `diagnostics.rs` `lint_stdin`, ruff 0.17.7)
//! with the buffer's path as the file name: the closest `.ruff.toml`, `ruff.toml` or
//! `pyproject.toml` with a `[tool.ruff]` table up from the file, its `extend` chain merged; else
//! ruff's defaults, with `target-version` from the closest `requires-python`. With
//! `force-exclude`, a file `exclude`, `extend-exclude` or the tool's own `exclude` names is left
//! alone, as ruff leaves a file it's given by name. What it can't read
//! (a settings file outside the folders the plugin was given) it doesn't see. The user's own
//! `~/.config/ruff` settings never apply: ruff's crates skip them on wasm32, and the plugin
//! couldn't read them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ruff_linter::linter::{ParseSource, lint_only};
use ruff_linter::package::PackageRoot;
use ruff_linter::packaging::detect_package_root;
use ruff_linter::settings::flags;
use ruff_linter::source_kind::SourceKind;
use ruff_python_ast::{PySourceType, SourceType};
use ruff_python_formatter::{FormatModuleError, format_module_source};
use ruff_text_size::Ranged;
use ruff_workspace::Settings;
use ruff_workspace::configuration::Configuration;
use ruff_workspace::pyproject::{find_fallback_target_version, find_settings_toml};
use ruff_workspace::resolver::{
    ConfigurationOrigin, ConfigurationTransformer, Project, match_any_exclusion,
    resolve_configuration, resolve_root_settings,
};

/// The ruff release the crates are from, as `ruff --version` prints it after `ruff `.
pub const RUFF_VERSION: &str = ruff_linter::VERSION;

/// The file names ruff reads its settings from: a save of one may change what applies, as a
/// new closest file.
pub const SETTINGS_FILES: [&str; 3] = [".ruff.toml", "ruff.toml", "pyproject.toml"];

/// The diagnostic set the plugin publishes.
pub const SET: &str = "ruff";

/// What ruff's settings are for a file, and where they came from.
pub struct Resolved {
    pub settings: Settings,
    /// The settings files read, the closest first and then those it extends, in order; none for
    /// ruff's defaults.
    pub files: Vec<PathBuf>,
}

/// No CLI overrides: the settings are the files' alone.
struct AsWritten;

impl ConfigurationTransformer for AsWritten {
    fn transform(&self, config: Configuration) -> Configuration {
        config
    }
}

/// The settings ruff uses for the file at `path`, as for `--stdin-filename <path>` run in its
/// folder; for a buffer with no path, ruff's defaults. An unreadable or invalid settings file is
/// an error, as it is for ruff, naming the file.
pub fn resolve(path: Option<&Path>) -> Result<Resolved, String> {
    let folder = path.and_then(Path::parent);
    if let Some(folder) = folder {
        let found = find_settings_toml(folder).map_err(|error| format!("{error:#}"))?;
        if let Some(file) = found {
            let project = resolve_root_settings(&file, &AsWritten, ConfigurationOrigin::Ancestor)
                .map_err(|error| format!("{error:#}"))?;
            return Ok(Resolved {
                settings: project.settings,
                files: extends(file),
            });
        }
    }
    let configuration = Configuration {
        target_version: folder
            .and_then(find_fallback_target_version)
            .map(ruff_python_ast::PythonVersion::from),
        ..Configuration::default()
    };
    let root = folder.unwrap_or(Path::new("/"));
    let project =
        Project::resolve(configuration, root, &AsWritten).map_err(|error| format!("{error:#}"))?;
    Ok(Resolved {
        settings: project.settings,
        files: Vec::new(),
    })
}

/// `file` and the settings files its `extend` chain reads, in order, found as ruff's resolver
/// finds them: each `extend` is relative to the file naming it. A chain is a file or two, so
/// resolving each link's rest again costs little.
fn extends(file: PathBuf) -> Vec<PathBuf> {
    let mut files = vec![file];
    while let Some(last) = files.last() {
        // The merged configuration keeps the first file's own `extend`.
        let Ok(configuration) = resolve_configuration(last, ConfigurationOrigin::Ancestor) else {
            break;
        };
        let (Some(extend), Some(folder)) = (configuration.extend, last.parent()) else {
            break;
        };
        let next = ruff_linter::fs::normalize_path_to(extend, folder);
        if files.contains(&next) {
            break;
        }
        files.push(next);
    }
    files
}

/// Ruff's settings by folder, resolved once each and kept until a file they may come from is
/// saved.
#[derive(Default)]
pub struct SettingsCache {
    by_folder: HashMap<PathBuf, Rc<Resolved>>,
}

impl SettingsCache {
    /// The settings for the file at `path`, and whether they were resolved just now. One that
    /// doesn't resolve isn't kept: the next call tries again.
    pub fn get(&mut self, path: Option<&Path>) -> Result<(Rc<Resolved>, bool), String> {
        let folder = path
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        if let Some(resolved) = self.by_folder.get(&folder) {
            return Ok((Rc::clone(resolved), false));
        }
        let resolved = Rc::new(resolve(path)?);
        self.by_folder.insert(folder, Rc::clone(&resolved));
        Ok((resolved, true))
    }

    /// The file at `path` was saved: drops every folder's settings if it can change them, as a
    /// file one was read from, or one named as settings files are, which may be a new closest
    /// one. Says whether it did.
    pub fn saved(&mut self, path: &Path) -> bool {
        let named =
            (path.file_name()).is_some_and(|name| SETTINGS_FILES.iter().any(|file| name == *file));
        let read = (self.by_folder.values())
            .any(|resolved| resolved.files.iter().any(|file| file == path));
        if named || read {
            self.clear();
        }
        named || read
    }

    /// Drops every folder's settings, as when a save may have been missed.
    pub fn clear(&mut self) {
        self.by_folder.clear();
    }
}

/// What a file is formatted or checked by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Format,
    Check,
}

/// Whether ruff leaves the file at `path` alone for `tool` when it's given the file by name:
/// with `force-exclude`, when the file or a folder above it in the project matches `exclude`,
/// `extend-exclude` or the tool's own `exclude` (`match_any_exclusion`, as `ruff server` asks).
pub fn excluded(path: Option<&Path>, settings: &Settings, tool: Tool) -> bool {
    let Some(path) = path else {
        return false;
    };
    if !settings.file_resolver.force_exclude {
        return false;
    }
    let (lint, format) = match tool {
        Tool::Check => (Some(&*settings.linter.exclude), None),
        Tool::Format => (None, Some(&*settings.formatter.exclude)),
    };
    match_any_exclusion(path, &settings.file_resolver, lint, format).is_some()
}

/// How a format went.
#[derive(Debug, PartialEq, Eq)]
pub enum Formatted {
    Unchanged,
    Changed(String),
    /// Not a file ruff formats: a notebook, a path ruff takes for something else, or one the
    /// settings exclude.
    Skipped,
}

/// `text`, the file at `path`, formatted as `ruff format` would. A syntax error is an error, as
/// it is for ruff, with ruff's message.
pub fn format(text: &str, path: Option<&Path>, settings: &Settings) -> Result<Formatted, String> {
    let Some(source_type) = python_source(path) else {
        return Ok(Formatted::Skipped);
    };
    if excluded(path, settings, Tool::Format) {
        return Ok(Formatted::Skipped);
    }
    let options = settings
        .formatter
        .to_format_options(source_type, text, path);
    match format_module_source(text, options) {
        Ok(printed) => {
            let code = printed.into_code();
            Ok(if code == text {
                Formatted::Unchanged
            } else {
                Formatted::Changed(code)
            })
        }
        Err(FormatModuleError::ParseError(error)) => Err(format!("ruff can't parse it: {error}")),
        Err(error) => Err(error.to_string()),
    }
}

/// What kind of Python the file at `path` holds, as ruff tells by its name: none for a
/// notebook, which the editor shows as JSON, or for what isn't Python.
fn python_source(path: Option<&Path>) -> Option<PySourceType> {
    match path.map(SourceType::from) {
        None => Some(PySourceType::Python),
        Some(SourceType::Python(PySourceType::Ipynb)) => None,
        Some(SourceType::Python(source_type)) => Some(source_type),
        Some(_) => None,
    }
}

/// How bad a finding is: a syntax error, or one of ruff's rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// One edit of a fix, a byte range of the text and what replaces it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// A finding: a byte range of the text, as the editor's diagnostics take it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub start: usize,
    pub end: usize,
    pub severity: Severity,
    /// The rule's code, as `F401`, or ruff's id for what has none, as `invalid-syntax`.
    pub code: String,
    pub message: String,
    /// Ruff's fix: the plugin doesn't offer it yet (that takes a `language` provider's code
    /// actions); the parity test compares it.
    pub fix: Vec<Edit>,
}

/// What `ruff check` finds in `text`, the file at `path`, ordered by where each starts. A
/// notebook, a path ruff takes for something other than Python, or one the settings exclude,
/// gives nothing.
pub fn check(text: &str, path: Option<&Path>, settings: &Settings) -> Vec<Finding> {
    let Some(py_source_type) = python_source(path) else {
        return Vec::new();
    };
    if excluded(path, settings, Tool::Check) {
        return Vec::new();
    }
    let source_type = SourceType::Python(py_source_type);
    let Ok(Some(source_kind)) = SourceKind::from_source_code(text.to_owned(), source_type) else {
        return Vec::new();
    };
    let linter = &settings.linter;
    let package = path.and_then(Path::parent).and_then(|parent| {
        detect_package_root(parent, &linter.namespace_packages).map(PackageRoot::root)
    });
    let result = lint_only(
        path.unwrap_or(Path::new("-")),
        package,
        linter,
        flags::Noqa::Enabled,
        &source_kind,
        py_source_type,
        ParseSource::None,
    );
    let mut found: Vec<Finding> = (result.diagnostics.iter())
        .map(|diagnostic| {
            let range = diagnostic.range().unwrap_or_default();
            let fix = diagnostic.fix().map(|fix| {
                (fix.edits().iter())
                    .map(|edit| Edit {
                        start: edit.start().to_usize(),
                        end: edit.end().to_usize(),
                        text: edit.content().unwrap_or_default().to_owned(),
                    })
                    .collect()
            });
            Finding {
                start: range.start().to_usize(),
                end: range.end().to_usize(),
                severity: if diagnostic.is_invalid_syntax() {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                code: diagnostic.secondary_code_or_id().to_owned(),
                message: diagnostic.concise_message().to_string(),
                fix: fix.unwrap_or_default(),
            }
        })
        .collect();
    found.sort_by(|a, b| (a.start, a.end, &a.code).cmp(&(b.start, b.end, &b.code)));
    found
}

/// The edit that turns `old` into `new`: what lies between the lines they start and end with
/// in common, so the editor keeps the carets and marks outside it.
pub fn edit(old: &str, new: &str) -> Edit {
    let prefix = common_lines(old.split_inclusive('\n'), new.split_inclusive('\n'));
    let (old_rest, new_rest) = (&old[prefix..], &new[prefix..]);
    let suffix = common_lines(
        old_rest.split_inclusive('\n').rev(),
        new_rest.split_inclusive('\n').rev(),
    );
    Edit {
        start: prefix,
        end: old.len() - suffix,
        text: new[prefix..new.len() - suffix].to_owned(),
    }
}

/// The length in bytes of the lines `a` and `b` begin with alike.
fn common_lines<'a>(a: impl Iterator<Item = &'a str>, b: impl Iterator<Item = &'a str>) -> usize {
    a.zip(b)
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum()
}

/// The one-based line and column, in characters, of byte `offset` of `text`, as ruff's JSON
/// output gives a location.
#[allow(dead_code, reason = "the tests spell findings as ruff's JSON does")]
pub fn line_column(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    let line_start = before.rfind(['\n', '\r']).map_or(0, |at| at + 1);
    let line = before.matches('\n').count() + before.matches('\r').count()
        - before.matches("\r\n").count();
    (line + 1, before[line_start..].chars().count() + 1)
}
