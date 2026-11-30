---
task_uid: "01m8kzr1cq5yqcnvamagsw3tht"
task: "T2237"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.3.1-preview.2 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines from 0.3.1-preview.1 to 0.3.1-preview.2"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.3.1-preview.2.md has New/Improved/Fixed sections in release-notes/0.3.1-preview.1.md's style, lists only user-visible changes since v0.3.1-preview.1, and passes scripts/check-release-version.sh --notes 0.3.1-preview.2"
    required: true
    manual: false
---

# Bump the workspace version to 0.3.1-preview.2 for the v0.3.1-preview.2 release

Bump the workspace version to 0.3.1-preview.2 for the v0.3.1-preview.2 release (user-approved 2026-11-29: cut the next preview once Mac main's GitHub CI is green on Linux and the check job; Windows stays red until helium's Windows CI chores land, as it was for preview.1).

Changes, nothing else:
- Cargo.toml `[workspace.package]` `version = "0.3.1-preview.1"` -> `"0.3.1-preview.2"`.
- Cargo.lock: refresh the workspace crates' versions with `cargo update --workspace` (no build). Only workspace crates' `version` lines change.
- release-notes/0.3.1-preview.2.md (new): start from `scripts/draft-release-notes.sh --since v0.3.1-preview.1 --version 0.3.1-preview.2`, then rewrite it for users in the style of release-notes/0.3.1-preview.1.md: `## New`, `## Improved`, `## Fixed`, one plain sentence per user-visible change since v0.3.1-preview.1, naming settings and commands as the app shows them. Leave out internal work (kiln reuse refactors, test, flake, CI and lane-tooling changes, and remote plumbing that users can't reach yet). New first-party grammars reach users through the grammar registry without an app release: list them in one `## New` bullet ("Syntax highlighting you can install for ..."), alphabetical (Ada, CUE, Rego and any others on main by then). Include, if still on main: Lean 4 language server and the Lean Goals panel; file associations (files.associations); the title bar polish (branch and folder icons, ahead/behind arrows); language server health in the status item; installing plugins from the signed index, plugin descriptions and plugin key bindings in Keyboard Shortcuts; all operators in one colour; Kotlin var underline; the breakpoint lane left of the line numbers; more Mermaid diagram types; faster jump-scroll; Check for Updates following the channel; Windows cancel no longer leaving MSYS/Cygwin grandchildren; AI chat and agents withheld from remote windows; and whatever else on main by then is user-visible.

No product code, test or settings change. Ask before any cargo command that builds. The lead tags the landed commit `v0.3.1-preview.2` and pushes the tag; the release workflow does the rest.

## Implementation notes

- `cargo update --workspace` changed 47 `version` lines in Cargo.lock and nothing else.
- Reused `scripts/draft-release-notes.sh` for the draft and `scripts/check-release-version.sh` for the checks.
- Two items on the spec's include list are on main but users can't reach them at 7c57e6768, so the notes leave them out (C3: user-visible changes only):
  - Installing plugins from the signed index: no command calls `Workbench::install_from_registry` (only tests do); `docs/specs/sjy93wb17c-install-plugins-from-the-signed-index-in.md` C5 records this and names follow-up T735 for the command.
  - AI chat and agents withheld from remote windows: no remote window can open, since `hosts_for` (`crates/fe-workbench/src/workbench.rs`) refuses every remote location.
- Plugin descriptions are listed for installed plugins only (`extensions_picker.rs` reads the manifest's).
- Also left out as unreachable: port forwarding, remote terminals and tasks, the tenmoku-server socket path, the agent lane record (`open_lane` has no caller yet) and the fe-acp disconnect fix (the app doesn't depend on fe-acp).
- Also left out: fixes to faults that arrived after v0.3.1-preview.1 (the Mermaid label repair, T2219; the language server kill, T2234); the Luau scanner patch, which the grammar registry delivers; and edge hardening with no effect a user would notice (T612, T622, T625).
- Bold function definitions (T2225) are already in the v0.3.1-preview.1 themes, so they aren't listed.
