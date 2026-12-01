---
task_uid: "01m8hjcbqx4wpe6n2tr7v2jfzq"
task: "T473"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "`tests::lsp_status_add_ons::status_item_shows_primary_state_when_primary_never_placed` and `tests::lsp_status_add_ons::failed_add_on_appended_in_error_tone` pass"
    required: true
    manual: false
  - id: "C2"
    text: "`tests::lsp_status_add_ons::restart_and_log_reach_both_servers_by_name_and_root` passes (log picker lists the primary and the add-on)"
    required: true
    manual: false
  - id: "C3"
    text: "`tests::lsp_status_add_ons::missing_add_on_raises_one_info_toast_naming_the_npm_package` passes; the toast text comes from crates/fe-workbench/l10n/en-US/lsp.ftl"
    required: true
    manual: false
  - id: "C4"
    text: "`tests::lsp_status_add_ons::missing_add_on_toast_is_not_repeated_for_a_second_document_or_a_restart` passes and a missing add-on shows no status text"
    required: true
    manual: false
---

# Show the lead server in the status item, restart and list logs for every configured server, and toast once naming the npm package when a built-in add-on is missing (LSP add-ons W3, T1645)

# Show the lead server in the status item, restart and list logs for every configured server, and toast once naming the npm package when a built-in add-on is missing (LSP add-ons W3, T1645)

Spec: §6.3 (status, restart, missing add-on), §6.2 (restart/log row), §7 (Lead unavailable, UI), §8 row W3. DECISION CHANGE (user, 2026-11-12, Q2): a missing built-in add-on is NOT silent. When its launch fails with "not found", raise ONE info toast per add-on per session (not per document or per root) that names the npm package to install (for css-variables-language-server: `css-variables-language-server`). No status text and no consent prompt beyond the root's. The failure stays in the add-on's log; the lead's features are unaffected; like any stopped server it is not relaunched until a restart, a settings change or a new spec. A missing primary still shows "stopped: ... not found" as today.

Row: status item (the configured lead by `Lsp::lead`, the hover list, a failed add-on), Restart Language Server for every configured server by (name, root), the Language Server Log picker over `Lsp::route`, and the one-time missing-add-on toast.

Toast mechanics: `toast::show(cx, Toast::info(tr!("workbench-lsp-..." , ...)))` in lsp.rs (see the "workbench-lsp-cant-restart" error toast, lsp.rs ~2144). New user text goes in crates/fe-workbench/l10n/en-US/lsp.ftl (that file is added to --scope); lsp.rs is already in the l10n lint's migrated list. The npm package name must come from the spec (A1 adds `ServerSpec::package`; A9 sets it for css-variables-language-server), not a literal in lsp.rs.

Test file: crates/fe-workbench/src/tests/lsp_status_add_ons.rs (primary never placed under an untrusted root: the item shows the primary's state; restart and the log reach both servers by name and root; a missing add-on raises exactly one info toast naming the npm package, and a second document or a restart does not raise another).

Read the design sections named above before starting. Do not widen --scope; if a file outside it is needed, stop and say so.
