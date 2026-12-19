---
task_uid: "01ma6x3aqkkkyjf3gqqnhqkad6"
task: "T2620"
rev: 2
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T2259

Findings of the review of T2259 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-runlog/src/cargo.rs:392: Cached git dependencies still lose their diagnostic association. Cargo can replay warnings without emitting a Compiling line; their artifact creates an entry with path=None, so this filter excludes them even after finish(). Their warnings therefore have no crate badge or row navigation. The new tests only exercise git entries with Compiling lines.
  fix: Retain source-location metadata from artifacts, such as manifest_path, alongside package identity and use it to associate replayed diagnostics. Add a cached git warning regression with no Compiling line.
  instances: crates/fe-runlog/src/cargo.rs:392

- F2 medium crates/fe-runlog/src/cargo.rs:397: Git attribution treats any matching ancestor directory name as package identity. For packages one and two in one checkout, a diagnostic from one/src/two/mod.rs is assigned to package two. Package directories also need not match package names. Additionally, checkout matching discards the checkout hash and URL host, so distinct sources with the same repository basename and revision can be conflated. This can put badges and Problems navigation on the wrong crate, contrary to the exact-association fix.
  fix: Associate diagnostics using verified package source roots or package-tagged structured diagnostics instead of directory-name guesses. Preserve source distinctions and leave genuinely ambiguous matches unassigned. Add tests for nested module names matching another package and distinct repositories sharing a basename.
  instances: crates/fe-runlog/src/cargo.rs:387, crates/fe-runlog/src/cargo.rs:397

## Implementation notes

- A diagnostic read from stderr goes to the registry or git crate whose folder,
  from `manifest_path` in its JSON records, holds the file (F1, F2). Folder
  names no longer pick between a repository's packages.
- A crate with no such record (it failed) is still matched by its `Compiling`
  line, only when it's the sole one that could be in the file's checkout. When
  one could be nested inside a known package's folder, the file is left
  unassigned.
- `stderr_diagnostics_find_their_downloaded_crate` expected the folder-name
  guess; it now expects no crate there.
- Shared test helpers moved to `crates/fe-runlog/tests/support/mod.rs`.
