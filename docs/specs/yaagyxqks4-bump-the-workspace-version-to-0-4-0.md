---
task_uid: "01m9xr2afvrwxqehyaagyxqks4"
task: "T2517"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.4.0-preview.8 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines from 0.4.0-preview.7 to 0.4.0-preview.8"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.4.0-preview.8.md has New/Improved/Fixed sections in release-notes/0.4.0-preview.6.md's style, carrying everything in release-notes/0.4.0-preview.7.md and adding at least Compare any two files (T2321), the Help menu (T2013) and remote debugging (T2070), with no Internal or Unsorted section"
    required: true
    manual: false
---

# Bump the workspace version to 0.4.0-preview.8 for the v0.4.0-preview.8 release (preview.7 never published)

v0.4.0-preview.7 was tagged on 1917e11d7 but its Release run failed (tenmoku-server's linux musl builds, fixed by T2506), so nothing was published. Users go from 0.4.0-preview.6 straight to 0.4.0-preview.8. The lead chose a new version rather than moving the preview.7 tag.

Follow docs/release/channels.md "Cutting a preview", steps 1-4:
1. Start release-notes/0.4.0-preview.8.md from release-notes/0.4.0-preview.7.md (its whole New/Improved/Fixed content still applies, since preview.7 never shipped), then add what a user would notice from the commits since the tag: `git log 1917e11d7..HEAD`. `scripts/draft-release-notes.sh --version 0.4.0-preview.8` drafts from v0.4.0-preview.7 and can help with those. Worth adding:
   - New: Compare any two files: Select for Compare, Compare with Selected and Compare Selected in the project tree's menu, and `tenmoku --diff` (T2321); a Help menu with Documentation, Keyboard Shortcuts and Report an Issue (T2013); remote debugging: debug adapters run on the remote host (T2070).
   - Improved: the gutter reserves room for the next digit from the first frame, so typing past row 999 doesn't shift the text (T2286).
   - Fixed: Linux tenmoku-server downloads build again (T2506) only if it reads as a user-visible fix; otherwise leave it out.
   Leave out the syntax diff models and bench (no UI yet), flake fixes, CI and Cargo.lock-only commits. Leave release-notes/0.4.0-preview.7.md unchanged.
2. Short bullets under `## New`, `## Improved`, `## Fixed` only, in release-notes/0.4.0-preview.6.md's style; no Internal or Unsorted section.
3. Set `version` under `[workspace.package]` to `0.4.0-preview.8`; refresh Cargo.lock with `cargo check --workspace`.
4. One version bump commit with Cargo.toml, Cargo.lock and the notes. Don't tag: the lead tags after it lands.
