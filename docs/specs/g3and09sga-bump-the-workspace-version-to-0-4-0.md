---
task_uid: "01m91a09pnx0qwkeg3and09sga"
task: "T2362"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.4.0-preview.3 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines from 0.4.0-preview.2 to 0.4.0-preview.3"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.4.0-preview.3.md has New/Improved/Fixed sections in release-notes/0.4.0-preview.2.md's style, lists only user-visible changes since v0.4.0-preview.2, and passes scripts/check-release-version.sh --notes 0.4.0-preview.3"
    required: true
    manual: false
---

# Bump the workspace version to 0.4.0-preview.3 for the v0.4.0-preview.3 release

The user asked (12-04) to cut the next preview, 0.4.0-preview.3, once T1715 (first-party tenmoku.paths plugin) lands.

Follow docs/release/channels.md "Cutting a preview", steps 1-4:
1. `scripts/draft-release-notes.sh --version 0.4.0-preview.3` (drafts from v0.4.0-preview.2).
2. Edit release-notes/0.4.0-preview.3.md into what a user would notice, in release-notes/0.4.0-preview.2.md's style: short bullets under `## New`, `## Improved`, `## Fixed` only; delete Internal and Unsorted. Worth naming: the tenmoku.paths first-party plugin (T1715); Less and Verse (UEFN) syntax; COBOL fixed-format highlighting (sequence and identification areas, column-7 comment and debug lines); css-variables-language-server as a built-in add-on for CSS, SCSS and Less; extension-contributed debug adapters; What's New and the Settings page show the running channel; one buffer per path across lanes (LaneBuffers). Under Fixed: a command the model runs no longer inherits the editor's ANTHROPIC_API_KEY; test lenses no longer run cargo metadata in a root before it is trusted; debug launch waits for configuration-done instead of an early stop; opening a file never marks it dirty. Leave out tests, CI, flaky-test fixes, Windows/macOS test fixes, batch seams, dependency bumps, refactors with no behaviour change, and review follow-ups nobody would notice.
3. Set `version` under `[workspace.package]` to `0.4.0-preview.3`; refresh Cargo.lock with `cargo check --workspace`.
4. One version bump commit with Cargo.toml, Cargo.lock and the notes. Don't tag: the lead tags after it lands and main's GitHub CI has run.

## Implementation notes

Where the release notes differ from the spec's list, following C3 (only user-visible changes since
v0.4.0-preview.2):

- "Opening a file never marks it dirty" is left out. The fix is Mac T1828 (d609f464e), an ancestor
  of v0.4.0-preview.2; the commit in this range (4ecf99332) changes no code for it.
- The running channel is named for What's New only. T1995 (2d66f03a3) changes the What's New
  heading and its notes lookup, not the Settings page.
- Two lane record fixes (T366, T380) are listed under Fixed: they fix lost pending changes in lane
  code that v0.4.0-preview.2 already has.
- The Paths plugin is not in the signed index, so its bullet says how to install it.

No components were added.
