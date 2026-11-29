---
task_uid: "01m8fnasz0bk7jp1a3dhjptm06"
task: "T2188"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "`lean_goal::tests::plain_goal_is_asked_at_the_utf16_position`, `lean_goal::tests::a_null_goal_asks_the_term_goal_and_decodes_its_range`, `lean_goal::tests::no_lean_session_is_server_down` and `lean_goal::tests::dropping_the_future_cancels_the_request` pass"
    required: true
    manual: false
  - id: "C2"
    text: "`lean_goals_panel::lean_goals_panel_tests::shows_the_goals_at_the_caret_and_follows_it`, `lean_goals_panel::lean_goals_panel_tests::a_late_reply_to_an_older_ask_is_dropped`, `lean_goals_panel::lean_goals_panel_tests::term_goal_none_and_no_server_states` and `lean_goals_panel::lean_goals_panel_tests::hidden_panel_asks_nothing` pass"
    required: true
    manual: false
  - id: "C3"
    text: "`lean.show_goals` (\"Show Lean Goals\") is in the palette with no default key binding or menu item, docs/user/src/reference/commands.md is regenerated (crates/fastedit/tests/user_docs_fresh.rs passes), and every string the panel shows is in crates/fe-workbench/l10n/en-US/lean_goals.ftl"
    required: true
    manual: false
---

# Lean Goals panel: the tactic goals at the caret from $/lean/plainGoal, else the expected type from $/lean/plainTermGoal

# Lean Goals panel: the tactic goals at the caret from $/lean/plainGoal, else the expected type from $/lean/plainTermGoal

User request (2026-11-27): Lean 4 language server support. The card before this one makes `lake serve` the built-in `lean`
server; this card adds the one Lean feature that has no LSP equivalent and that Lean users work from: the goal view
(VS Code's infoview, reduced to plain text). The infoview's RPC widgets (`$/lean/rpc/*`) are out of scope.

## Why native, not a plugin

A first-party plugin could reach the server (`lsp.request` to a built-in `lsp:lean`), draw mono text in a panel and get
selection events, but plugin calls end at `kiln_plugin::limits::CALL_DEADLINE` (100 ms by default,
kiln/crates/kiln-plugin/src/limits.rs:18), and `$/lean/plainGoal` waits until the server has elaborated up to the
position: seconds on a first open. So the request lives in fe-lsp and the panel in fe-workbench.

## Server facts (leanprover/lean4 v4.36.0, src/Lean/Data/Lsp/Extra.lean)

- `$/lean/plainGoal`, client -> server request, params `TextDocumentPositionParams`. Result `null` (no tactic proof at
  the position) or `{ rendered: string /* markdown, "no goals" when done */, goals: string[] /* pretty-printed, empty
  when all accomplished */ }`.
- `$/lean/plainTermGoal`, same params. Result `null` or `{ goal: string, range: Range }`: the expected type of the term
  at the position.
- Both wait for elaboration at that position, and honour `$/cancelRequest`. Positions are LSP positions in the
  session's negotiated encoding (Lean offers UTF-16; Lean source is full of non-ASCII: `∀ → ⟨ ⟩ ℕ ⊢`).

## fe-lsp: crates/fe-lsp/src/lean_goal.rs

`LspManager::lean_goal(&self, buffer: BufferId, offset: usize) -> impl Future<Output = Result<Option<LeanGoal>, LspError>>`,
exported from lib.rs, with `LeanGoal { goals: Vec<String>, term: Option<TermGoal> }` and
`TermGoal { goal: String, range: Range<usize> }` (`#[non_exhaustive]`, with `new`, as `Hover`).

- Sent to the buffer's lead session, only while the buffer's language is `lean`; otherwise `Err(LspError::ServerDown)`
  (also with no session), and nothing is started.
- Admitted at the buffer's current version and encoded as hover.rs does for one server (requests.rs `Gate`, the
  document's sent version, the session's position encoding): `offset` is a byte offset in that version.
- `$/lean/plainGoal` first; `Some(LeanGoal { goals, term: None })` for a non-null reply (`goals` empty means no goals
  left). On `null`, `$/lean/plainTermGoal` at the same position: `Some(LeanGoal { goals: vec![], term: Some(..) })` with
  `range` decoded to bytes of the version the request was made on, or `Ok(None)` when that is `null` too. A reply that
  doesn't parse is `Err` (logged), never a panic.
- No deadline of fe-lsp's own: the caller drops the future to give up, which cancels the in-flight request by its wire id
  (as custom.rs and hover.rs do).

## fe-workbench: crates/fe-workbench/src/lean_goals_panel.rs

A sidebar panel like the Hierarchy panel (hierarchy_panel.rs, its `SIDEBAR`): `DockPanel::new("lean_goals")`, name
"Lean Goals", an existing icon (no new asset), `show_command: "lean.show_goals"`, a new `DockOp::ShowLeanGoals`, order after
the quickfix list (update dock.rs's last-order assertion and the pin in sidebar_panels_tests.rs), `always_on_rail: false`,
`focus_on_show: false` (the caret stays in the editor, so the goals follow typing).

- Command `lean.show_goals`, titled "Show Lean Goals" (commands.ftl), in the palette; no default key binding and no menu
  item (so no keymap or menu pins move). Regenerate docs/user/src/reference/commands.md with
  `cargo run -p fastedit --example gen_user_docs`.
- While shown, it follows the focused editor. For a `lean` buffer it asks `lean_goal` at the newest cursor's head once the
  caret and text have been still for 100 ms, and asks again after every caret move or edit. A newer ask drops the
  older future (cancelling it). Hidden, it asks nothing and drops what's in flight.
- Every reply is checked when it lands against the ask it answers (buffer, buffer version, offset and an ask generation);
  a reply to an older ask is dropped, whatever order replies arrive in.
- What it shows, all strings in a new crates/fe-workbench/l10n/en-US/lean_goals.ftl:
  - goals: a header with the count ("1 goal", "3 goals", Fluent plural), then each goal string as returned, in mono,
    one block per goal; `goals` empty: "No goals";
  - a term goal only: "Expected type" and the goal in mono;
  - `Ok(None)`: "No goal at the cursor";
  - focused editor not `lean`, or none: "Open a Lean file to see its goals";
  - `Err(ServerDown)`: "No Lean server is running for this file"; other errors: the same line as `Ok(None)`, logged;
  - waiting: "Waiting for Lean…" above whatever was last shown (it stays, so the view doesn't flicker while typing).
- Text in the panel is selectable or at least copyable as a whole (a "Copy" pane action, like the Hierarchy panel's
  actions) so a goal can be pasted.

## Tests (new files only)

crates/fe-lsp/src/lean_goal_tests.rs, declared from lean_goal.rs (`#[cfg(test)] #[path = "lean_goal_tests.rs"] mod tests;`),
over the fake server (crates/fe-lsp/src/tests/fake.rs scripted replies):

- `lean_goal::tests::plain_goal_is_asked_at_the_utf16_position`: a buffer `theorem t : ∀ n : ℕ, n = n := by\n  rfl\n` with
  the offset after `ℕ, ` on line 0; the fake records `$/lean/plainGoal` with `textDocument.uri` and the UTF-16 character
  count; the same buffer on a session that negotiated UTF-8 gets the byte count. Reply `goals` reach the caller.
- `lean_goal::tests::a_null_goal_asks_the_term_goal_and_decodes_its_range`: plainGoal `null`, plainTermGoal
  `{ goal: "ℕ", range }` with a range after non-ASCII text; the `TermGoal.range` is the right bytes. Both `null`: `Ok(None)`.
- `lean_goal::tests::no_lean_session_is_server_down`: a buffer of another language, and a `lean` buffer with no session, each
  answer `Err(ServerDown)` and start nothing.
- `lean_goal::tests::dropping_the_future_cancels_the_request`: the fake holds its reply; dropping the future makes it
  receive `$/cancelRequest` with that request's id.

crates/fe-workbench/src/lean_goals_panel_tests.rs, declared from lean_goals_panel.rs, over `tests::lsp::Lsp` (the
hierarchy_panel_tests.rs pattern), with a fake `lean` server scripted for both methods:

- `lean_goals_panel::lean_goals_panel_tests::shows_the_goals_at_the_caret_and_follows_it`: two goals render with the
  count header; moving the caret re-asks at the new offset and renders the new reply; `goals: []` renders "No goals".
- `lean_goals_panel::lean_goals_panel_tests::a_late_reply_to_an_older_ask_is_dropped`: the reply for the first offset is
  released after the second ask's reply; the panel shows the second.
- `lean_goals_panel::lean_goals_panel_tests::term_goal_none_and_no_server_states`: a term goal shows "Expected type"; both
  null shows "No goal at the cursor"; a non-Lean editor shows "Open a Lean file…"; a `lean` buffer with the server turned
  off shows "No Lean server…".
- `lean_goals_panel::lean_goals_panel_tests::hidden_panel_asks_nothing`: with the panel hidden, caret moves and edits send
  no `$/lean/plainGoal`; showing it asks once.

Lean isn't on CI; no real-server test. The human check task covers a real `lake serve`.

## Notes for the lead

Linux-OK: fe-lsp and fe-workbench GPUI tests run headless; no OS cfg, no screenshot golden. Expect the usual pins for a new
sidebar panel (sidebar_panels_tests.rs, dock.rs order assertion). If registering the panel needs a file outside the scope
(fe-workbench/src/lsp.rs is busy with T1739/T1741/T2069/T2109/T2110 and is deliberately out), stop and say so.

Do not widen --scope; if a file outside it is needed, stop and say so.

## Implementation notes

- **Signature (agreed with the lead, rev 2):** `LspManager::lean_goal(buffer, version, offset)` takes the version, as
  `hover` does. The offset is admitted at the version the caller computed it on, and a server that has moved on answers
  `Unavailable("buffer changed")`, never a rebased position.
- **manager.rs (rev 2 scope):** two `pub(crate)` helpers. `commands(server)` hands lean_goal.rs the actor's command
  sender, so plainTermGoal is admitted through the actor (which mirrors the request ids) only after plainGoal answers
  `null`. `language_id_of(buffer)` is the `languageId` the buffer is synced as. Only `lean` is asked.
- **Reused:** requests.rs `call_raw` and server.rs `Command::Admit` for both requests (custom.rs's path), `Admitted::position`
  and `Admitted::offsets` for encoding and decoding, the fake server's scripted replies and `Reply::Never` for the held
  reply. In fe-workbench: `tests::lsp::Lsp` (the hierarchy_panel_tests.rs pattern), lsp.rs `routed_language` (unchanged)
  to tell a Lean buffer, the dock's `dock_item!` with a `PaneAction` (search_panel.rs's pattern) for Copy, `SidebarPanel`
  and `LAZY_TOOLS` for the lazy panel, `verbatim!` for the `SidebarPanel` name, as ai_changes_panel.rs does.
- **Copies to share (follow-up):** crates/fe-lsp/src/tests/mod.rs's `Started`, `manager` and `answer` (mod.rs:149,
  mod.rs:61, mod.rs:297) are private to `tests`, which `lean_goal::tests` can't reach, so lean_goal_tests.rs:24 (`started`),
  :71 (`answer`) and :100 (`position`, also tests/hover.rs:26) are small copies. Making them `pub(crate)` in tests/mod.rs
  would let a test module beside its source file use them.
- **Following:** the workbench tells the panel what to follow each frame (`Workbench::follow_lean_goals`, called from its
  render beside `follow_active_editor`, which is in workbench_chrome.rs and out of scope). A change of the shown flag,
  the buffer, its version or the offset starts a new generation and drops the task in flight (cancelling its request).
  The panel is in `LAZY_TOOLS`, so it rejoins a saved bottom-panel group when made.
- **Server turned off, in the test:** `[lsp.servers.lean] enabled = false` written to the user settings and reloaded,
  as extension_snippets_tests.rs turns gopls off.
