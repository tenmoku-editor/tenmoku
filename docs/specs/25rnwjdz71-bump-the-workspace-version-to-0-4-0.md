---
task_uid: "01m8swptw6eynx7c25rnwjdz71"
task: "T2257"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.4.0-preview.1 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines from 0.3.1-preview.2 to 0.4.0-preview.1"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.4.0-preview.1.md has New/Improved/Fixed sections in release-notes/0.3.1-preview.2.md's style, lists only user-visible changes since v0.3.1-preview.2, and passes scripts/check-release-version.sh --notes 0.4.0-preview.1"
    required: true
    manual: false
---

# Bump the workspace version to 0.4.0-preview.1 for the v0.4.0-preview.1 release

The user asked (12-01) to cut the next preview as 0.4.0-preview.1: the next stable is 0.4.0, not 0.3.1 (docs/release/channels.md: a preview names the stable it leads up to).

Follow docs/release/channels.md "Cutting a preview", steps 1-4:
1. `scripts/draft-release-notes.sh --version 0.4.0-preview.1` (drafts from v0.3.1-preview.2).
2. Edit release-notes/0.4.0-preview.1.md into what a user would notice, in release-notes/0.3.1-preview.2.md's style: short bullets under `## New`, `## Improved`, `## Fixed` only; delete Internal and Unsorted. Worth naming: COBOL, VBScript, VBA/VB6 and VB.NET syntax; the consent prompts when a project's language server command, Python environment, task or launch configuration changed after trust (and the grant-time fs.write warning); a remote connection downloads and verifies the matching tenmoku-server; test lenses reload cargo targets when Cargo.toml changes; port forwards with an exact port bind first. Leave out tests, CI, Windows test fixes, refactors with no behaviour change, and review follow-ups nobody would notice.
3. Set `version` under `[workspace.package]` to `0.4.0-preview.1`; refresh Cargo.lock with `cargo check --workspace`.
4. One version bump commit with Cargo.toml, Cargo.lock and the notes. Don't tag: the lead tags after it lands.
