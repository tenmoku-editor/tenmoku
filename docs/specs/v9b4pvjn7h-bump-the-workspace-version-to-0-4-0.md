---
task_uid: "01m9c8y5tpmx99nev9b4pvjn7h"
task: "T2402"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.4.0-preview.5 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines from 0.4.0-preview.4 to 0.4.0-preview.5"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.4.0-preview.5.md has New/Improved/Fixed sections in release-notes/0.4.0-preview.4.md's style, listing at least the undo-tree vim commands (T2300) and the dark-theme embedded shading fix (T2400), and no Internal or Unsorted section"
    required: true
    manual: false
---

# Bump the workspace version to 0.4.0-preview.5 for the v0.4.0-preview.5 release

The user asked (12-09 ~02:10Z) to cut the next preview, 0.4.0-preview.5, now that T2400 (dark-theme embedded shading) has landed (a2086df3e).

Follow docs/release/channels.md "Cutting a preview", steps 1-4:
1. `scripts/draft-release-notes.sh --version 0.4.0-preview.5` (drafts from v0.4.0-preview.4).
2. Edit release-notes/0.4.0-preview.5.md into what a user would notice, in release-notes/0.4.0-preview.4.md's style: short bullets under `## New`, `## Improved`, `## Fixed` only; delete Internal and Unsorted. Worth naming:
   - New: Vim over the undo tree: g- and g+ step through change numbers across branches, :undo {N}, :earlier/:later by count, time and write, and :undolist (T2300); setting editor.underline_reassigned turns off the reassigned-variable underline (T2201).
   - Improved: completion, hover and signature help fade in over 80 ms at their final place (T2289).
   - Fixed: embedded-language shading was too faint on dark themes; it is now about twice as strong on the 9 dark bundled themes (T2400).
   Check each review follow-up commit since v0.4.0-preview.4 (T2175, T2365, T2393) and name any a user would notice. Leave out tests, CI and release-workflow hardening, perf budgets tooling, refactors with no behaviour change (local_time move, Restricted Mode plumbing not yet visible), flaky-test fixes and dependency bumps.
3. Set `version` under `[workspace.package]` to `0.4.0-preview.5`; refresh Cargo.lock with `cargo check --workspace`.
4. One version bump commit with Cargo.toml, Cargo.lock and the notes. Don't tag: the lead tags after it lands.
