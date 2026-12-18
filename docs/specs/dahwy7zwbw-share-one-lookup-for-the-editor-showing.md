---
task_uid: "01ma37z6e65grwpgdahwy7zwbw"
task: "T2564"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "rg -n 'oldest_version\\(\\) \u003c= version' crates/fe-workbench/src lists only extension_snippets.rs's editor_at and notebook.rs's anchor resolve"
    required: true
    manual: false
  - id: "C2"
    text: "sql_completions and ignore_assist's shown_buffer and completion_request get their editor from editor_at or editor_asked_in, with no copy of the edits-before-offset check"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest -p fe-workbench sql_completion_tests ignore_assist_tests dockerignore_tests extension_snippets_tests tests::emmet_ passes with no test changed"
    required: true
    manual: false
---

# Share one lookup for the editor showing a buffer at a version: sql_completion and ignore_assist use extension_snippets' editor_asked_in

## Problem

Review findings flagged the same "the editor showing `buffer` at `version` or later" lookup, written out
three times in fe-workbench although a shared one exists:

- `crates/fe-workbench/src/extension_snippets.rs:461` `editor_asked_in`: the shared one (emmet.rs:649 and
  `snippet_completions` use it). Finds the open editor whose snapshot has `id() == buffer`,
  `version() >= version` and `oldest_version() <= version`, then requires no edit since `version` reached
  before `offset`.
- `crates/fe-workbench/src/sql_completion.rs:99-111` (`sql_completions`): a verbatim copy of both halves.
- `crates/fe-workbench/src/ignore_assist.rs:242` `shown_buffer` (the lookup, used by `hover_request` at :173)
  and `:553-559` (`completion_request`: `shown_buffer` plus a copy of the edits-before-offset check).

## Change

- In `extension_snippets.rs`, split `editor_asked_in` in two: a new `pub(crate) fn editor_at(cx, workbench:
  &Workbench, buffer, version) -> Option<Entity<EditorView>>` (the lookup alone), and `editor_asked_in`
  calling it and keeping its offset check. No behaviour change for its callers.
- `sql_completion.rs`: `sql_completions` gets its editor from `editor_asked_in` and drops its copy.
- `ignore_assist.rs`: `shown_buffer` is built on `editor_at` (it keeps reading the model's path and disk stamp
  from the editor it returns); `completion_request` uses `editor_asked_in` instead of its own
  edits-before-offset check.
- `notebook.rs:565`, `fe-editor` `ghost_text.rs:172` and `last_edit.rs:61` check whether an *anchor* still
  resolves in a snapshot: a different job, left alone.

## Implementation notes

- Reused `editor_asked_in` (`extension_snippets.rs`), split so the lookup alone is `editor_at`.
- T2414 F5: completions from a schema being read again are marked incomplete.
- T2414 F2, in part: two unaliased tables of the same name are qualified as `schema.table`
  (`qualifier_tests` in `sql_completion.rs`, inline because `sql_completion_tests.rs` is out of scope).
  F5 has no test of its own for the same reason.
- Follow-up, outside this scope:
  - F2: `SELECT aux.users.|` still resolves the first `users`, since `completion_context`
    (`crates/fe-db/src/context.rs:316`) keeps only the last identifier before the dot.
  - F4: an empty incomplete list is closed by `completions_landed`
    (`crates/fe-gpui/src/completion_menu.rs:435`), so with automatic suggestions off the first
    completion before the schema is read is never retried. It needs fe-gpui: the menu's trigger is
    private to that crate.
