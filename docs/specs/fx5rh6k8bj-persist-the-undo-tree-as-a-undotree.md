---
task_uid: "01m97zdkvtz0g6qqfx5rh6k8bj"
task: "T852"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Upgrade: tests/undo_tree_store.rs a_v1_record_from_the_base_build_loads: a v1 .undo committed under crates/fe-buffer/tests/fixtures/undo_v1/ (written by the base build with a fixed clock and path; how is noted beside it) imports as a one-branch tree with seq 1..n, the same texts after each undo and redo as on main, and no .undotree present"
    required: true
    manual: false
  - id: "C2"
    text: "Downgrade: tests/undo_tree_store.rs passes v1_record_is_unchanged (for a linear history the written .undo is byte-identical to the fixture; for a branched one the .undo equals what export_undo writes for a twin buffer holding only the current branch, and decodes with VERSION 1 and no trailing bytes), an_older_builds_later_record_wins (a different v1 .undo written after the tree, as an old build would, is what read imports; the stale .undotree is ignored and replaced on the next write), and orphan_and_unknown_trees (an .undotree without .undo is ignored and pruned; an unknown tree version is ignored and left alone; a corrupt one is removed under the lock only if unchanged)"
    required: true
    manual: false
  - id: "C3"
    text: "Round trip and caps: tests/undo_tree_store.rs branches_survive_a_round_trip (export, write, read, import into a fresh buffer: same seq, parent and times, and text_at equal for every node) and tree_record_is_capped (at most MAX_ENTRIES nodes and MAX_BYTES of edits across the tree; the .undo's entries kept first, then abandoned branches newest-made first; never a node without its parent; .undotree written before .undo, and a torn or mismatched tree falls back to .undo)"
    required: true
    manual: false
  - id: "C4"
    text: "No regression: crates/fe-buffer/tests/undo_store.rs, fe-gpui's persistent-undo tests (pane_item.rs, pane_item_tests.rs) and fe-workbench's undo_persist_tests.rs pass unchanged; UndoStore's read, write, remove and prune keep their signatures, so crates/fe-gpui/src/pane_item.rs and crates/fastedit/src/main.rs don't change"
    required: true
    manual: false
  - id: "C5"
    text: "docs/decisions/\u003clane\u003e-undo-tree-store.md records the .undotree format and read rule, the write order, the upgrade behaviour, and the downgrade behaviour (an old build reads the unchanged .undo; branches made before a downgrade are dropped once an old build rewrites .undo; nothing on the current line is lost)"
    required: true
    manual: false
  - id: "C6"
    text: "Import keeps save marks per origin (T851 review F5, F6): tests/undo_tree_store.rs passes another_origin_keeps_its_root_saves (compact an applied Ai edit, save, make and compact a user edit, import a matching user record: both saves stay on the Ai origin's root) and imported_saves_match_history_writes (a fresh buffer holding \"a\", saved, imports a record with an applied insert of \"a\": the node lists the save, history_writes reports that node's transaction, and stops reporting it once the node is abandoned)"
    required: true
    manual: false
---

# Persist the undo tree as a .undotree sidecar next to the unchanged v1 .undo: branches survive reopening a file, and 0.4.0-preview.1 still reads its history after a downgrade (Mac T2388)

# Persist the undo tree as a .undotree sidecar next to the unchanged v1 .undo, safe across upgrade and downgrade

Split from T2299 (`l`). Depends on the in-memory undo tree card (fe-buffer branches, `seq`,
`undo_tree`, `text_at`, `set_redo_branch`, `undo_to`). This half makes the tree survive
closing and reopening a file (editor.persistent_undo) without breaking the v1 `.undo`
record that 0.4.0-preview.1 installers already write and read.

## Today (main)

`crates/fe-buffer/src/undo_store.rs`: `<dir>/<key>.undo`, magic `feundo\0\n`, `VERSION` 1,
checksum; `Buffer::export_undo` (buffer.rs) keeps the user's newest run (applied, then the
redo chain), capped at `MAX_ENTRIES` 1000 / `MAX_BYTES` 4 MiB; `import_undo` rebuilds it by
real edits. An unknown version is ignored and left alone; a record that doesn't decode is
**removed**, and the v1 decoder rejects trailing bytes. The app's callers
(`crates/fe-gpui/src/pane_item.rs` flush and import, `crates/fastedit/src/main.rs` prune) go
through `UndoStore::read/write/remove/prune` and `UndoRecord`; keep those signatures so
neither caller changes (`UndoRecord` is built only inside fe-buffer, so it can carry the
tree).

## What to build

`<key>.undo` stays exactly v1, written as today from the current branch (an old build must
read it, and treats anything it can't decode as corrupt and deletes it, so nothing may be
appended to it and its VERSION stays 1). The tree goes in a sidecar `<key>.undotree`
(its own magic or version 2, owner path, checksum) holding every node with seq, parent,
time and forward batches, plus the checksum of the `.undo` record it was written with.
`export_undo` / `import_undo` carry the tree (buffer.rs is in scope for that).

- **Write:** `.undotree` first, then `.undo`, each by temp file + rename under the store's
  lock (temp names `.<key>.undotree.<pid>-<n>.tmp`). A crash between leaves a tree whose
  link doesn't match, which read ignores.
- **Read:** use `.undotree` only if it decodes, its owner path matches, its version is
  known and its link equals the current `.undo`'s checksum; else import `.undo` as a
  one-branch tree (seq 1..n in entry order). An unknown tree version is ignored and left
  alone; a corrupt one is removed under the lock only if still the bytes that didn't read.
  `remove` and `prune` take both files; an `.undotree` with no `.undo` is pruned.
- **Upgrade (0.4.0-preview.1 → this):** v1 records load as linear trees. Nothing lost.
- **Downgrade (this → 0.4.0-preview.1 or older):** the old build reads `.undo`, which is the
  current branch exactly as it would have written it, so u/<C-r> history is intact. It
  doesn't know `.undotree` (its `is_record_name` wants `.undo`), so it neither reads nor
  prunes nor deletes it. If the old build then writes a new `.undo`, the link no longer
  matches, and when the user upgrades again the newer linear record wins: abandoned
  branches made before the downgrade are dropped, the current line is not. Its temp-file
  sweep may delete a stale `.<key>.undotree.*.tmp` older than an hour, which is harmless.
- **Caps:** the tree record holds at most `MAX_ENTRIES` nodes and `MAX_BYTES` of edits in
  all: first exactly the entries the `.undo` holds, then abandoned branches, newest made
  first, oldest dropped first, never a node without its parent chain. `MAX_FILE_LEN`
  applies to each file.
- Save marks are not persisted (v1 doesn't persist them either).

Write `docs/decisions/<lane>-undo-tree-store.md`: the sidecar format, the read rule, the
write order, and the upgrade and downgrade behaviour above.

## Tests

`tests/undo_tree_store.rs`:

- Upgrade from a committed v1 fixture written by the **base build** (main before this card)
  under `tests/fixtures/undo_v1/`, with a note beside it saying how it was made (fixed clock,
  fixed path).
- The `.undo` for a linear history is byte-identical to the fixture; for a branched history
  the `.undo` equals what `export_undo` gives a twin buffer holding the current branch only.
- Branches round-trip; a later `.undo` (as an old build writes after a downgrade) wins and
  the stale tree is ignored then replaced; orphan and unknown-version trees; caps; write
  order and torn trees.

Existing `crates/fe-buffer/tests/undo_store.rs` and fe-gpui's persistent-undo tests
(`pane_item.rs` tests, `pane_item_tests.rs`) and fe-workbench's `undo_persist_tests.rs` pass
unchanged.

## Out of scope

The in-memory tree (previous card), vim (T2300), the panel (T2301), persisting other
origins' history or save marks, any UI, any change to the v1 `.undo` format.

## Rev 4: round 3's highs to fix (all line-ending nodes in the stored tree)

Rev 3 hit the review cap with three highs. Rev 4 starts fresh review rounds; fix all three, add a round-trip test for
each, and run `rgt finish` once.

- **F1 (buffer.rs ~1490):** a tree whose current branch has no text-changing entries is never stored. Insert text,
  undo it, then change the line ending: the insert is abandoned, the line-ending node has no batches, and export
  returns None before exporting the tree, so closing the file loses both nodes. Store the tree even when the v1 record
  has no text entries; test reopening such a history.
- **F6 (buffer.rs ~1594/1600):** the cap gives line-ending nodes room before the `.undo`'s retained entries are
  reserved. A text edit then 1,000 alternating line-ending changes drops the text edit from the tree though `.undo`
  keeps it. Reserve capacity for every retained `.undo` entry first (with dependencies and line-ending nodes), then
  add the rest; test that boundary.
- **F7 (buffer.rs ~1550, ~1974):** a backup restore that changes line endings is stored only as an edit, so the
  rebuild loses its line-ending transition; a later line-ending node can fail the scratch rebuild and drop the whole
  tree to linear. Persist and replay the restore's line-ending transition with its edits; test a backup with another
  line ending, then branching and a line-ending change.

## Implementation notes

- **Shape.** `UndoRecord` gains `tree: Option<UndoTreeRecord>`: the user's
  whole tree (`nodes: Vec<UndoTreeNode>` in history order, each with its
  real parent, `with`, undone rank, `chosen`, its `batches` and an optional
  line-ending switch; plus `last`, the root's line ending and `unwind`). Since
  review round 2 it stands apart from the entries.
  It is `None` for a one-branch history of text changes made in order, and
  then no `.undotree` is written.
  So a linear history's files are exactly what they were. The existing
  tests that list the store's files (`store_writes_0600_…`, fe-workbench
  `store_files`) and compare `read` with `export_undo` pass unchanged. The
  cost: a linear history is renumbered 1..n on reopen, as a v1 upgrade is.
- **Format, read rule, write order, caps, upgrade and downgrade** are in
  `docs/decisions/fx5rh6k8bj-undo-tree-store.md`.
- **Reused:** the v1 codec, refactored into shared `put_batches` /
  `Reader::batches` / `open_file` / `seal` helpers with byte-identical output
  (checked against the base build's fixture). Also `write_temp`, the store's
  `lock`, `read_record_file`, `remove_if_present` and the corrupt-cleanup rule
  (now `UndoStore::remove_unchanged`, shared by both files). On the buffer
  side: `revert` / `forward_batch` (export walks a snapshot copy as
  `plan_walk` does), `undo_node` / `redo_node` / `change_line_ending` (import
  walks to each node's made-from state), `state_of`'s definition of a state,
  and `write_mark` (F6). The v1 import now goes through the same rebuild, as
  a one-branch tree. Nothing parallel was added.
- **l10n:** `crates/fe-buffer/l10n-allow.toml` (out of scope) pins the
  literal `".{key}.{EXTENSION}.{}-{}.tmp"`, so the `.undo` temp name keeps
  that literal and the `.undotree` one is marked `verbatim!`. No new
  user-facing strings were added, so `fe-buffer.ftl` is unchanged.
- **C3 tests:** besides `branches_survive_a_round_trip` and
  `tree_record_is_capped`, the write order and the torn or mismatched trees
  are in `tree_written_first_and_torn_trees_fall_back` in the same file.
- **Import numbering fix:** before, the edit that takes the text back to the
  record's start used up change number 1, so a v1 import numbered its
  entries 2..n+1. Numbers now start after the buffer's own `last` as it was
  before the import (C1: 1..n).
- **Review round 1 (F1–F4):**
  - F1: a branch hangs from the record state equal to its parent state, the
    set of text-changing nodes applied, compared by an order-free hash. Late
    trees, branches past line-ending steps, and backup restores keep their
    branches.
  - F2: each branch node records `chosen`, and import restores it.
  - F3: a `.undotree` is pruned only with its `.undo`.
  - F4: a tree whose branches don't apply is left out, and the entries are
    imported as one branch instead of `Invalid`.
  - Tests in `tests/undo_tree_store.rs`: `a_late_tree_keeps_its_branches`,
    `a_branch_past_a_line_ending_step_is_kept`,
    `a_restored_backups_branch_is_kept`,
    `a_chosen_branch_off_the_current_branch_is_kept`,
    `prune_ages_a_tree_with_its_undo`,
    `a_tree_whose_branch_does_not_apply_imports_its_entries`.
- **Review round 2 (F1, F5):** the tree record now stands apart from the
  `.undo`'s entries. It holds every kept node with its own parent, `with`
  list, undone rank, redo flag and change. Line-ending steps are nodes with a
  `LineEnding` change. The history order is recorded, so a late tree's undo
  order comes back too.
  - Import rebuilds the tree on a scratch buffer first. It uses the tree only
    if that ends at the buffer's text and line ending.
  - Tests:
    - `round_trip` checks every node's seq, parent, `with`, time and
      `text_at`, plus current, redo, last and line ending; that re-export
      gives the same tree; and that `u` / `<C-r>` walks match.
    - `a_late_tree_keeps_its_shape`: a late node, the no-state text after
      undo takes n from under t, and a node made `with` t.
    - `line_ending_steps_are_kept`: line-ending nodes on a branch and on the
      current branch, with seq, parent and undo/redo of the line ending after
      a reopen.
    - `a_branch_from_before_the_entries_is_kept` replaces
      `branches_from_before_the_record_are_left_out`.
    - `a_branch_from_before_the_records_root_is_left_out` covers the cap cut.
- **Rev 4 (round 3's F1, F6, F7):**
  - F1: a history with no text change on its current branch still exports
    a record. Its `.undo` has no entries, and its tree holds the line-ending
    step and any abandoned branch.
  - F6 (rev 4 round 1 redo): the `.undo` is chosen exactly as the base
    build chooses it. The tree reserves its entries and the text changes
    between them first, then fills with the rest; a line-ending step that
    doesn't fit is left out (not cut as a root), what hung from it is
    rehung on its parent, and the kept nodes' line-ending switches are
    worked out again from their new states.
  - F7: a node can carry both edits and a line-ending switch
    (`UndoTreeNode::line_ending`). A restore from a backup in another line
    ending keeps its switch, and the rebuild sets it on the transaction.
  - `UndoChange` is gone: a node has `batches` plus an optional
    `line_ending`.
  - Tests: `a_line_ending_only_history_is_kept`,
    `undo_entries_come_first_among_line_ending_steps` (one edit under
    `MAX_ENTRIES - 1`, `MAX_ENTRIES` and `MAX_ENTRIES + 5` steps: the
    `.undo` bytes match the base build's, the tree keeps the edit and the
    newest step, and a reopened buffer undoes to the edit and back), and
    `a_restore_in_another_line_ending_is_kept`.
- **Known limits** (decision record, "Limits"):
  - When the caps cut the applied side, nodes hanging from a node that was
    cut hang from the record's root.
  - A rebuilt restore doesn't recreate the buffer's restore bookkeeping
    (dirty flag, encoding).
