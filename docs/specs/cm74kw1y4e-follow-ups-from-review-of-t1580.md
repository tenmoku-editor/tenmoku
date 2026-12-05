---
task_uid: "01m8t2pmdtj2z4vkcm74kw1y4e"
task: "T2259"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1580

Findings of the review of T1580 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-runlog/src/cargo.rs:317: Any compiler-artifact permanently clears the new running predicate, including a build-script artifact. A cached build script followed by Compiling never appears running; a newly compiled build script stops the bar while the library is still compiling. The existing build-script fixture demonstrates the multiple-artifact sequence, but the new snapshot test covers only one artifact per package.
  fix: Track compilation completion separately from whether any artifact was received, accounting for build-script and subsequent target artifacts. Add snapshot tests covering build-script artifacts both before and after Compiling.
  instances: crates/fe-runlog/src/cargo.rs:317

- F3 medium crates/fe-workbench/src/build_runner.rs:485: Dependency diagnostics cannot reliably reach their crate rows. The actual runner uses json-render-diagnostics, whose stderr messages have an empty package, while registry and git spans have no dir; their errors therefore receive no badge and cannot be selected through the row. For messages that do name a package, matching only its name also assigns diagnostics incorrectly when multiple versions or sources share that name.
  fix: Retain enough package identity and diagnostic metadata to associate messages with the exact span, including registry/git packages and duplicate names. Use that association for both counts and Problems navigation, with regression tests for these cases.
  instances: crates/fe-workbench/src/build_runner.rs:475, crates/fe-workbench/src/build_runner.rs:485

- F4 medium crates/fe-workbench/src/build_runner.rs:860: Crate navigation silently works only for the build currently loaded into Problems. After another build finishes, selecting an older retained run and clicking its warning/error row does nothing because kept.listed differs. Rows with diagnostics in a running build likewise cannot navigate before completion. This contradicts the specified crate-row interaction.
  fix: Load or retain the selected run's diagnostics when its crate row is activated, then select the matching problem. Keep automatic latest-build updates separate from explicit historical navigation, and test older-run and live-diagnostic clicks.
  instances: crates/fe-workbench/src/build_runner.rs:860

## Implementation notes

- F1: the parser tracks `done` (an artifact of a non-build-script target) apart
  from `artifact`. Cargo doesn't say how many targets a package has, so the
  first such artifact ends the running state; later ones only lengthen the span.
- F3: `BuildMessage::span` is the exact crate: by package id for JSON
  messages, and for stderr ones (what `json-render-diagnostics` gives) by the
  file's registry or git checkout folder. Ambiguous cases (the same name and
  version from two registries; a git repository's root package beside others)
  get no crate rather than a wrong one. The message format is unchanged, so the
  Output view is too.
- F4: `show_crate_problems` reads and lists the clicked run's problems when the
  panel doesn't have them. `Kept::newest_ended` orders the automatic listing
  apart from what is shown.
- Reused: `build_problems`, `select_source_problem` and the panel's build
  source; the tests' `project`, `record` and fake `cargo`.
