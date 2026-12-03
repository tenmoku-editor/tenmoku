---
task_uid: "01m8xy2dgt631b5m8gqp051fna"
task: "T450"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "In a folder with no consent record whose trust comes from an ancestor's decision, a project file's language server command does not start until the user allows it in the consent prompt"
    required: true
    manual: false
  - id: "C2"
    text: "In such a folder a task or launch entry asks before its first run"
    required: true
    manual: false
  - id: "C3"
    text: "A folder the user decided itself keeps today's behaviour: what is there at trust is consented"
    required: true
    manual: false
---

# A new folder under a trusted parent has its project language servers, tasks and launch entries consented with no prompt at all: a folder trusted only by an ancestor asks before each first runs (security review 2 W1) (Mac T2303)

Security review 2 (2026-12-01), finding W1. Needs the user's ruling before a lane starts (see "Decision").

## The gap

Trust is inherited from the nearest decided ancestor (`kiln/crates/kiln-core/src/trust.rs:123`), and a folder trusted that way is never asked about (`kiln/crates/kiln-shell/src/trust.rs:403-407`: no prompt unless `trust_of(folder) == Undecided`). On the first read of a folder with no consent record, everything its files run is granted silently: project `[lsp]` commands (`crates/fe-workbench/src/lsp_project_consent.rs:527-560`, `if !seen { … decision: Decision::Granted`) and tasks and launch entries (`crates/fe-workbench/src/run_consent.rs:451-458`, "Only a folder with no record has what's there consented to").

Together: the user once trusted `~/code`. They clone a hostile repository into `~/code/evil` and open it. No trust prompt and no consent prompt appear, and its `.tenmoku/settings.toml` `[lsp.servers.x] command = "./x.sh"` starts on the first matching file open. Its `.tenmoku/extensions` language servers, tasks and launch entries are consented the same way.

The silent first grant is sound when the user answered the trust prompt for this very folder (they were told what trust allows). It is not when the folder was never shown to them.

## Decision (user)

Proposed: a folder trusted only by an ancestor's decision gets no silent first grant. Its project-file programs ask through the existing consent prompt the first time each would run (language servers when they would start; tasks and launch entries when run), exactly as a changed entry does today. A folder the user decided itself keeps today's behaviour. The alternative (ask the trust prompt for every new folder under a trusted parent) is noisier and changes what "trust the parent" means.

## The fix (if the proposal stands)

- `RootTrust` exposes whether the resolved root's trust is its own decision or an ancestor's (`TrustStore` already has the map: own decision is `folders.get(folder)`).
- `lsp_project_consent` and `run_consent`: when the folder has no record and its trust is inherited, write a record with no grants (so each entry is new and asks), instead of granting what's there.
- Workspace extensions' language servers (`.tenmoku/extensions`, consent keyed by their directory) follow the same rule.
- The prompt text needs no change.

## Tests

New files, one behaviour each: `crates/fe-workbench/src/tests/inherited_trust_lsp_consent.rs` (a project server command in a folder under a trusted parent waits for consent; the same in a folder trusted itself starts) and `crates/fe-workbench/src/tests/inherited_trust_run_consent.rs` (a task in a folder under a trusted parent asks before its first run).


## USER decision (2026-12-02)

No: trusting a parent folder does not let a later clone start its own server command unprompted. Inherited trust asks once per program (the proposed answer).

## Implementation notes

- `kiln_shell::trust::decided_itself` gives a folder's own decision, not an
  ancestor's, from kiln-core's existing `TrustStore::decided` (no kiln-core
  change was needed). It's a free function beside `decided` rather than a
  `RootTrust` method, as both consent paths work from a folder path and the
  app, not from a workbench's `RootTrust`.
- `lsp_project_consent::withhold`: a project file with no record whose root
  has no trusted decision of its own gets an empty record (session and
  consent file), then falls through to the "seen" path, so each server the
  file makes run other than the user's settings asks as a new one does.
- `run_consent::load`: with no record, `there(…)` is granted only when the
  folder is trusted itself; otherwise the first record has no entries, so
  the gate asks before each entry's first run.
- Workspace extensions' language servers (`.tenmoku/extensions`) needed no
  change: extension servers never get a first grant at trust (every one with
  no decision is pending in `lsp_consent::evaluate`), whatever the folder's
  trust.
- Reused: `tests::lsp::Lsp`, `tests::{Disk, no_servers, open_root, trust}`,
  `terminal_tabs_tests::{run, until}`, `trust::decide` (test re-export).
