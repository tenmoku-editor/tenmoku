---
task_uid: "01m77zvxgmw9wbkd7hkqv652w5"
task: "T1742"
rev: 4
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "`tests::registry::css_variables::is_add_on_beside_css_server_and_beside_ts_server_for_tsx` and `tests::registry::css_variables::settings_reach_workspace_configuration_and_watch_follows_them` pass"
    required: true
    manual: false
  - id: "C2"
    text: "`real_server_css_variables` exists in crates/fe-lsp/tests/real_server.rs as an #[ignore]d test that skips when the command is not installed"
    required: true
    manual: false
  - id: "C3"
    text: "settings-template.toml and docs list the built-in add-on, and scripts/lsp-real.sh and tools/lsp/package.json install css-variables-language-server"
    required: true
    manual: false
---

# Register css-variables-language-server as a built-in add-on for CSS, SCSS, Less and the languages that embed CSS (LSP add-ons A9, T1645)

# Register css-variables-language-server as a built-in add-on for CSS, SCSS, Less and the languages that embed CSS (LSP add-ons A9, T1645)

Spec: §2 (server facts, languages, settings, scan, root markers), §7 (Real server), §8 row A9. Approved answers: Q1 keep javascript, typescript and tsx in the languages; Q3 fixed blacklistFolders list (target, build, out, vendor, .worktrees added); Q4 covered by trust. Last card.

Row: css-variables-language-server in `builtin_specs` as an add-on: command and `--stdio`, section 2's languages, `package.json` marker, `settings.cssVariables`, `watch_files_from` / `watch_excludes_from` pointing into it, and `repoll_ms = 3000`. The spec carries its npm package name for W3's missing-add-on toast. Settings template and docs list it, and the slow-group real-server test (`#[ignore]`d, skips when the command isn't installed).

Tests: crates/fe-lsp/src/tests/registry/css_variables.rs (it is an add-on beside vscode-css-language-server for CSS and beside the TS server for `tsx`, its settings reach `workspace/configuration`, and its root-scoped watch follows those settings), plus `real_server_css_variables` in crates/fe-lsp/tests/real_server.rs.

Read the design sections named above before starting. Do not widen --scope; if a file outside it is needed, stop and say so.

## Implementation notes

- css-variables-language-server 2.8.4 registers
  `workspace/didChangeWorkspaceFolders`, since fe-lsp advertises
  `workspace.workspaceFolders`, and its Node process dies on a refusal.
  `registration.rs` now accepts it and sends nothing: a session's root never
  changes. Gate test:
  `tests::registration::workspace_folder_changes_register_and_send_nothing`.
- The `AddOns` fixture in fe-workbench turns the built-in add-on off, so its
  tests keep their two fake servers.
- Reused: the registry tests' `routed`, `open`, `configuration` and `server`
  helpers, the registration tests' `register`, `unregister` and `Settings`, and
  `real_server.rs`'s `Session` (a new `Server::CssVariables`).
  `registry/css_variables.rs` reads watched-file notifications with its own
  small `watched`; `sent_to` in `tests/registration/static_watch.rs` is private
  to that module.
