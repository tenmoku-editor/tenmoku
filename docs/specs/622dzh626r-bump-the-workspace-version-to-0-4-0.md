---
task_uid: "01m9vkwjv1fjz886622dzh626r"
task: "T2504"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.4.0-preview.7 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines from 0.4.0-preview.6 to 0.4.0-preview.7"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.4.0-preview.7.md has New/Improved/Fixed sections in release-notes/0.4.0-preview.6.md's style, listing at least Emmet Expand Abbreviation (T2444), Paste from History (T2452), Ask the Codebase (T2440), CSV table mode and view (T2319, T2320), the SQLite Databases panel and Run SQL (T2408, T2410) and remote reconnect, and no Internal or Unsorted section"
    required: true
    manual: false
---

# Bump the workspace version to 0.4.0-preview.7 for the v0.4.0-preview.7 release

The user asked (12-14 ~23:40Z) to cut the next preview, 0.4.0-preview.7, from current main.

Follow docs/release/channels.md "Cutting a preview", steps 1-4:
1. `scripts/draft-release-notes.sh --version 0.4.0-preview.7` (drafts from v0.4.0-preview.6).
2. Edit release-notes/0.4.0-preview.7.md into what a user would notice, in release-notes/0.4.0-preview.6.md's style: short bullets under `## New`, `## Improved`, `## Fixed` only; delete Internal and Unsorted. Worth naming:
   - New: Emmet Expand Abbreviation in HTML, JSX, Vue, Svelte, Astro, templates and CSS, with an [emmet] settings table (T2444); Paste from History, a picker over everything copied, cut or yanked (T2452); Ask the Codebase, a question picker with ranked code and `?` in quick open (T2440); CSV/TSV table mode, aligned columns and a pinned header (T2319), and a sortable, filterable table view (T2320); SQLite databases: the Databases panel (T2408), Run SQL with cmd-enter and a results grid (T2410), read-only and production connections (T2411), copy and export results (T2412), Query History (T2413), schema-aware SQL completion (T2414); regex help in the find bar (T2323); Pug and Helm template syntax (T2273, T2274) and Thymeleaf attributes in HTML; remote windows: run, test, format and notebook kernels on the host (remote processes), remote language servers (T2069), automatic reconnect with ptys, processes and watches resumed (T2333, T2336 and the phase 9 commits), detected ports offered in a toast and listed in a Ports tab, and `ports = [...]` in tasks and launch entries (T2066, T2067, T2491).
   - Improved: installed registry grammars update when the index publishes new files for them; a remote terminal shows Reconnecting… while its link is down.
   - Fixed: plugins with buffer access reach only buffers inside trusted roots; a plugin's log can no longer exhaust memory; a .venv written after trust no longer starts its Python language server unasked.
   Check every other commit since v0.4.0-preview.6 and name any a user would notice. Leave out the ruff wasm spike, the ecosystem design doc, perf measurements, shared-helper refactors, review follow-ups with no visible change, flaky-test fixes, CI fixes and Cargo.lock-only commits.
3. Set `version` under `[workspace.package]` to `0.4.0-preview.7`; refresh Cargo.lock with `cargo check --workspace`.
4. One version bump commit with Cargo.toml, Cargo.lock and the notes. Don't tag: the lead tags after it lands.

## Implementation notes

- Flake, for the lead to file: `login_path_is_the_login_shells` and
  `which_finds_a_bare_name_on_the_login_shells_path`
  (`crates/tenmoku-server/tests/process_service.rs:634`, `:644`) failed once
  under the full gate, both at about 2.0 s with `Path(None)`, which matches the
  2 s `LOGIN_SHELL_TIMEOUT` (`crates/fe-lsp/src/launcher.rs:621`) running out
  under load. Run alone they pass in 0.13 s.
