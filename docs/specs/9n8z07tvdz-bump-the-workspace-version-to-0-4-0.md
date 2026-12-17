---
task_uid: "01ma26zrvx5bxswb9n8z07tvdz"
task: "T2552"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.4.0-preview.9 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines from 0.4.0-preview.8 to 0.4.0-preview.9"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.4.0-preview.9.md has New/Improved/Fixed sections in release-notes/0.4.0-preview.8.md's style, covering at least Bookmarks, the Undo Tree panel, Compare two folders and the editable CSV/TSV table (T2546), with no Internal or Unsorted section"
    required: true
    manual: false
---

# Bump the workspace version to 0.4.0-preview.9 for the v0.4.0-preview.9 release

The user asked (12-17): "finish T2546 and then cut another release". This card is the version bump for v0.4.0-preview.9, after T2546 (CSV table edits write back to the text) lands.

Follow docs/release/channels.md "Cutting a preview", steps 1-4:
1. `scripts/draft-release-notes.sh --version 0.4.0-preview.9` (drafts from v0.4.0-preview.8), then edit release-notes/0.4.0-preview.9.md into what a user would notice from `git log v0.4.0-preview.8..HEAD`. Worth adding:
   - New: Bookmarks: Toggle Bookmark, named bookmarks, a Bookmarks view in the Explorer, Next/Previous Bookmark and Go to Bookmark… (T2520-T2522, T2325); the Undo Tree panel with its diff preview (T2528-T2530); Compare two folders (T2531-T2534); CSV and TSV files as an editable table: Show Table / Show Text in the tab, editing cells writes the fields back (T2543, T2545, T2546, and T2544's open-as-table default if it landed).
   - Improved: Open Remote: ssh sign-in prompts in the sign-in modal and Host field suggestions from recent hosts and ~/.ssh/config (T2536, T2537); popups (palette, pickers, menus, prompts, tooltips) stand off the editor with a raised surface, border and shadow (T2547); a remote debug session says the connection to the host was lost when its adapter stream drops (T2344).
   - Fixed: only what a user would notice (e.g. T2548's terminal-launch Sparkle fix if it landed; generated Go/pytest test tasks no longer borrow a tasks.toml entry's run consent, T2515).
   Leave out design docs, flake fixes, review follow-ups that change nothing visible, test-only and CI commits.
2. Short bullets under `## New`, `## Improved`, `## Fixed` only, in release-notes/0.4.0-preview.8.md's style; no Internal or Unsorted section.
3. Set `version` under `[workspace.package]` to `0.4.0-preview.9`; refresh Cargo.lock with `cargo check --workspace`.
4. One version bump commit with Cargo.toml, Cargo.lock and the notes. Don't tag: the lead tags after it lands.
