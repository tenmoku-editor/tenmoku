---
task_uid: "01m8wgq6sycf2jsc56swm1s6cv"
task: "T2352"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.4.0-preview.2 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines from 0.4.0-preview.1 to 0.4.0-preview.2"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.4.0-preview.2.md has New/Improved/Fixed sections in release-notes/0.4.0-preview.1.md's style, lists only user-visible changes since v0.4.0-preview.1, and passes scripts/check-release-version.sh --notes 0.4.0-preview.2"
    required: true
    manual: false
---

# Bump the workspace version to 0.4.0-preview.2 for the v0.4.0-preview.2 release

The user asked (12-02) to cut the next preview, 0.4.0-preview.2, once T2327 (Windows CI Clippy) lands and main's GitHub CI is green.

Follow docs/release/channels.md "Cutting a preview", steps 1-4:
1. `scripts/draft-release-notes.sh --version 0.4.0-preview.2` (drafts from v0.4.0-preview.1).
2. Edit release-notes/0.4.0-preview.2.md into what a user would notice, in release-notes/0.4.0-preview.1.md's style: short bullets under `## New`, `## Improved`, `## Fixed` only; delete Internal and Unsorted. Worth naming: open a remote folder over ssh:// (from the CLI, recents and reopen), with remote terminals and the `tenmoku file.rs` shim in a remote terminal; plugin language features (completion, hover, signature help, locations, symbols, code actions, inlay hints) and Install Plugin from Registry…; notebook cells (Run Cell / Run Below, shift-enter, text, error and image outputs); structural search and replace in the Search panel; debugger attach to a process and multiple debug sessions; terminal profiles; embedded languages shaded with a faint background; the language server status item (lead server, restart, logs). Under Fixed: git no longer runs an untrusted folder's filter drivers, fsmonitor or sshCommand when it's opened; a remote window no longer inherits this machine's trust for the same path; notebook kernels stop when their folder loses trust. Leave out tests, CI, Windows test fixes, refactors with no behaviour change, and review follow-ups nobody would notice.
3. Set `version` under `[workspace.package]` to `0.4.0-preview.2`; refresh Cargo.lock with `cargo check --workspace`.
4. One version bump commit with Cargo.toml, Cargo.lock and the notes. Don't tag: the lead tags after it lands.

## Implementation notes

- The notes leave out the `tenmoku.todos` plugin (T1714): it isn't in the signed index
  (extensions/plugins/todos/README.md), so a user can't get it from this release.
- Also left out: the remote client's memory caps (T2308, hardening of a remote support new in this
  preview) and review follow-ups with nothing a user would notice.
- Reused `scripts/draft-release-notes.sh` and `scripts/check-release-version.sh`.
