//! `known-problems.toml`: the problems `--check` doesn't fail on, each with
//! its reason. A table per language, a key per problem kind:
//!
//! ```toml
//! [latex]
//! parse-error = "upstream parses \\verb's argument as ERROR"
//! ```

use std::{collections::BTreeMap, fs, path::Path};

use crate::{Manifest, ProblemKind};

/// The checked-in allowlist.
const CHECKED_IN: &str = include_str!("../known-problems.toml");

/// The allowlist: a reason for each language's known problem kinds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownProblems {
    reasons: BTreeMap<String, BTreeMap<ProblemKind, String>>,
}

impl KnownProblems {
    /// `crates/fe-language-gallery/known-problems.toml`, as compiled in.
    pub fn checked_in() -> Self {
        Self::parse(CHECKED_IN).expect("known-problems.toml parses")
    }

    pub fn read(file: &Path) -> Result<Self, String> {
        let text =
            fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
        Self::parse(&text).map_err(|error| format!("{}: {error}", file.display()))
    }

    /// Refuses a key that isn't a [`ProblemKind`]'s name, and an empty
    /// reason.
    pub fn parse(text: &str) -> Result<Self, String> {
        let tables: BTreeMap<String, BTreeMap<String, String>> =
            toml::from_str(text).map_err(|error| error.to_string())?;
        let mut reasons = BTreeMap::new();
        for (language, kinds) in tables {
            let mut known = BTreeMap::new();
            for (name, reason) in kinds {
                let kind = ProblemKind::parse(&name).ok_or_else(|| {
                    let names: Vec<&str> = ProblemKind::ALL.iter().map(|k| k.name()).collect();
                    format!(
                        "[{language}] {name} isn't a problem kind; the kinds are {}",
                        names.join(", ")
                    )
                })?;
                if reason.trim().is_empty() {
                    return Err(format!("[{language}] {name} has no reason"));
                }
                known.insert(kind, reason);
            }
            reasons.insert(language, known);
        }
        Ok(Self { reasons })
    }

    /// Adds `language`'s `kind`, for `reason`.
    pub fn insert(&mut self, language: &str, kind: ProblemKind, reason: impl Into<String>) {
        (self.reasons.entry(language.to_owned()).or_default()).insert(kind, reason.into());
    }

    pub fn reason(&self, language: &str, kind: ProblemKind) -> Option<&str> {
        self.reasons.get(language)?.get(&kind).map(String::as_str)
    }

    /// Marks each of `manifest`'s problems this lists as known, with its
    /// reason.
    pub fn apply(&self, manifest: &mut Manifest) {
        for entry in &mut manifest.languages {
            for problem in &mut entry.problems {
                problem.known = self.reason(&entry.id, problem.kind).map(str::to_owned);
            }
        }
    }

    /// What this lists for the languages in `manifest` that they no longer
    /// have, as `<id>: <kind>`: entries to remove.
    pub fn stale(&self, manifest: &Manifest) -> Vec<String> {
        let mut stale = Vec::new();
        for entry in &manifest.languages {
            let Some(kinds) = self.reasons.get(&entry.id) else {
                continue;
            };
            for kind in kinds.keys() {
                if !entry.problems.iter().any(|problem| problem.kind == *kind) {
                    stale.push(format!("{}: {}", entry.id, kind.name()));
                }
            }
        }
        stale
    }
}
