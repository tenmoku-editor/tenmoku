---
task_uid: "01m8jwjdmv0kznxqg90waa3dx4"
task: "T777"
rev: 2
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T649

Findings of the review of T649 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-syntax/src/injection.rs:951: The injected ranges omit line terminators, so XML tokens on adjacent lines can merge. For example, `///<summary><see\n///cref="Foo"/></summary>` becomes `<summary><seecref="Foo"/></summary>` in the XML layer, losing the valid `see` tag and `cref` attribute. Existing tests always put a space after the prefix and miss this case.
  fix: Preserve line terminators between consecutive doc-comment contents while excluding each prefix, and add a highlighting regression test for a multiline tag whose continuation starts immediately after `///`.
  instances: crates/fe-syntax/src/injection.rs:951

- F2 medium crates/fe-syntax/src/injection.rs:925: Each new doc block scans its parent's children from the beginning, including every unrelated preceding member and comment. Highlighting many blocks therefore takes quadratic sibling visits, while even one short block near the end of a large class requires a full prefix scan. This can exhaust the production highlighting deadline before XML is painted; retries restart the same scan, and the tests disable the production budget.
  fix: Locate the run from the captured node by walking adjacent siblings backward and forward, stopping at its boundaries. Add a regression check that unrelated preceding members do not increase run-discovery work.
  instances: crates/fe-syntax/src/injection.rs:925

## Implementation notes

- F1: `DocRun::add` pushes, between a run's lines, the bytes from a line's end
  to the next line's row start (trailing blanks and the `\n`; buffers hold no
  `\r`). `push` merges them into the line's own range, so a layer still has one
  range per line. A node that takes its break (Rust's `///`) adds nothing. A
  run starting with an empty `///` line now starts its layer with a newline.
- F2: `DocRun::run_in` finds the run with a `TreeCursor`
  (`goto_first_child_for_byte`, then forward only) from 1, 2, 4, … rows before
  the matched line. It doesn't walk backward: `Node::prev_sibling` and
  `TreeCursor::goto_previous_sibling` can each rescan a parent's earlier
  children per step (vendor/tree-sitter/src/node.c, tree_cursor.c), which is
  quadratic over a long run. The test-only `RUN_SIBLINGS` counter checks that
  2000 preceding members visit no more children than one, and that visits
  grow linearly with a run's length.
- Reused: `push`, `content_ranges_after`, `last_row`, and the test file's
  `parsed` and `layers` helpers; `RUN_SIBLINGS` sits beside `QUERIED_ROOTS`.
- Scope: respecced to add the T649 decision doc, which described the old walk.

