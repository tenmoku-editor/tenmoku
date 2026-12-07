---
task_uid: "01m97zbx1qd9tsh7eprhndwna8"
task: "T851"
rev: 6
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Walks reach the exact text: fe-buffer proptest tests::undo_tree::any_walk_reaches_the_states_text (\u003e= 256 cases; one origin; random edit, undo, redo, undo_to and set_redo_branch) passes: after every op the text equals the text recorded when that state was made, undo_tree().current is that state's seq, and text_at(seq) for every node equals its recorded text while leaving version, history_revision and events unchanged"
    required: true
    manual: false
  - id: "C2"
    text: "Origins and conflicts unchanged: tests::undo_tree::walks_match_the_reference_with_other_origins passes, using ideal.rs's reference with an interleaved Ai origin: undo_to either fails with UndoError::Conflict leaving text, version, history_revision and undo_tree as they were, or the user's active transactions are exactly the path root-\u003eseq and the text passes ideal.rs's checks"
    required: true
    manual: false
  - id: "C3"
    text: "Branch semantics (tests/undo_tree.rs): a_new_change_after_undo_keeps_a_branch (after edit, undo, edit: redo() is Ok(None) as today, undo_tree has seqs 1,2 with parent 0 and current 2); change_numbers_times_and_sizes (seq from 1 in the order made, never reused, at_unix_ms from set_clock, inserted/removed bytes); saves_are_marked_on_any_node (a save made on a branch later abandoned stays on that node); redo_branch_only_from_its_fork (set_redo_branch refused unless the child's parent is the current state); undo_to_then_undo_and_redo_walk_that_branch; a_conflicting_undo_to_changes_nothing"
    required: true
    manual: false
  - id: "C4"
    text: "No regression: every existing fe-buffer, fe-editor and fe-vim test passes, and git diff main shows no change to an existing test file's assertions (only the new mod line in crates/fe-buffer/src/tests/mod.rs, and pub(super) on the ideal.rs reference items C2 reuses: Ideal, its undone set, new/edit/text, UniqueChars, random_batch, keeps_order); undo, redo, history_times, history_writes and export_undo give what they gave before for the current branch, and undo_store.rs is unchanged"
    required: true
    manual: false
  - id: "C5"
    text: "Limits: tests::undo_tree::limit_drops_abandoned_branches_first passes: under a small set_history_limit, abandoned leaves go first (least recently made first) before any current-branch entry, a branch forking at or before a dropped entry goes with it, no node is kept without its parent chain, history_bytes equals the kept entries' bytes, and compact_log drops branch entries by the undone-entry rule, counted in dropped"
    required: true
    manual: false
  - id: "C6"
    text: "Editor: crates/fe-editor/tests/undo_to.rs passes carets_land_as_the_last_step_would (EditorModel::undo_to leaves the same carets as the equivalent undo()/redo() sequence) and a_conflict_leaves_the_editor_as_it_was (text, carets and history_revision unchanged)"
    required: true
    manual: false
  - id: "C7"
    text: "docs/decisions/\u003clane\u003e-undo-tree.md records the in-memory model (a tree per origin, change numbers, the current branch, how other origins' entries interleave), the limit order, and the compact_log finding: how often the app compacts and that branches last at least as long as a redo chain does on main"
    required: true
    manual: false
  - id: "C8"
    text: "Order kept with a set-aside transaction (review 89jt71 F1, F6): tests::undo_tree::a_set_aside_transaction_keeps_undo_order passes: set aside an empty transaction t, make transaction n, then add t's first batch; undo takes back the same entry first as main does, alone and with an interleaved Ai origin, and text_at for every state made before still returns that state's recorded text (keep the transaction order undo uses separate from the tree's node states); and tests::undo_tree::a_set_aside_transaction_keeps_save_marks passes: history_writes keeps a save made at n (saved at once and after a delay) and a save at t notices a later batch on its ancestor n, with save membership worked out from branch ancestry or history order, not transaction id comparisons"
    required: true
    manual: false
---

# Undo tree in fe-buffer, in memory: an undo then a new change keeps the redos as a branch, numbered (nvim change numbers) and timed, walked with undo_to/text_at/set_redo_branch under the same origin and conflict rules, and EditorModel::undo_to (Mac T2387)

# fe-buffer keeps an undo tree in memory: branches instead of discarded redos, numbered and timed

Split from T2299 (`l`). User request (2026-12-02): "Can we create an undo tree view like
nvim?" This half is the in-memory model the vim card (T2300: `g-`/`g+`/`:undo N`/`:undolist`)
and the Undo Tree panel (T2301) stand on. Persisting the tree (the `.undotree` sidecar) is
the next card, which depends on this one; until it lands, a file reopened from the undo
store comes back as one branch, exactly as today.

## Today (main)

- `crates/fe-buffer/src/buffer.rs`: one `VecDeque<HistoryEntry>` per buffer, entries of
  every `Origin` interleaved. Undo and redo are selective by origin. A fresh batch from an
  origin calls `charge_batch` → `discard_redos(origin)`, which deletes that origin's undone
  entries (`redoable` counts them). That deletion is the only thing that makes the history
  linear.
- Each entry has `at_unix_ms` (`set_clock`), `history_times`, `history_writes` (save marks,
  `MAX_WRITES` 256), `history_revision`, `history_limit` (16 MiB per origin, oldest dropped,
  `dropped` counts) and `compact_log` (drops entries with a batch below the log floor).
- `export_undo` / `import_undo` (buffer.rs) feed `undo_store.rs`'s v1 `.undo` record from the
  user's current run. This card doesn't change the store.

## What to build

### 1. Branches, not discards

`discard_redos` stops deleting: the origin's redo chain becomes an abandoned branch hanging
off the state it was undone to (its fork). For each origin the history is now a tree of
that origin's transactions; other origins' entries stay where they are, and the existing
selective-undo and conflict rules are unchanged (a step whose text a later edit of another
origin changed fails with `UndoError::Conflict`).

Everything that exists keeps its meaning for the **current branch**: `undo`, `redo`,
`history_times`, `history_writes`, `export_undo`'s entries, `redoable`, the events. A new
change after an undo still leaves nothing for `redo` (as nvim's `<C-r>` after a new
change). No existing test's assertions change.

### 2. Numbers, times, sizes, save marks

Per origin, each transaction that reaches the tree gets a change number `seq`, from 1 in the
order made, never reused (nvim's change numbers, `:help undo-branches`); state 0 is before
the first change. A tree node gives its `seq`, parent `seq` (0 for the root), its
`TransactionId`, `at_unix_ms`, the bytes its batches insert and remove (applied forward),
and the numbers of the saves made at that state (`HistoryWrite::number`, kept for every
node, not only the current branch). Suggested API (names may differ; T2300 and T2301 use
these roles), in a new `crates/fe-buffer/src/undo_tree.rs` with the walk in buffer.rs:

- `Buffer::undo_tree(&self, origin: &Origin) -> UndoTree` — nodes by seq, the current
  state's seq, the last seq made.
- `Buffer::text_at(&self, origin, seq) -> Result<Text, UndoError>` — that state's text,
  computed on a clone; changes nothing (version, history_revision, events).
- `Buffer::set_redo_branch(&mut self, origin, child_seq) -> Result<(), _>` — at the
  current state, makes the branch through child `child_seq` the one `redo` reapplies; no
  text change; bumps `history_revision`. Refused unless `child_seq`'s parent is the current
  state.
- `Buffer::undo_to(&mut self, origin, seq) -> Result<Vec<(TransactionId, EditKind)>,
  UndoError>` — undo up to the common ancestor, `set_redo_branch`, redo down to `seq`;
  atomic: planned on a clone first, so a conflict anywhere on the path changes nothing.
  After it, `undo`/`redo` walk the branch it went to (nvim: the visited branch becomes
  the current one).
- fe-editor: `EditorModel::undo_to(seq)` (`crates/fe-editor/src/lib.rs`, beside
  `undo`/`redo`) for the model's own origin, through `EditorModel::undo`/`redo` step by
  step (after the same atomic check), so carets land as the last step's would and caret
  picks and redo selections still apply. T2300 (vim) does its own stepping with
  `set_redo_branch`; T2301 (the panel) calls this.

A new `UndoError` variant (e.g. for `set_redo_branch` off the fork) gets its message in
`crates/fe-buffer/l10n/en-US/fe-buffer.ftl`.

### 3. Limits

Abandoned branches count toward `history_bytes` and the history limit. Over the limit,
abandoned leaves go first, least recently made first, then the current branch's oldest
entries as today; a branch forking at or before a dropped entry goes with it. A node is
never kept without its parent chain. `compact_log` drops branch entries by the same rule as
undone entries (a batch below the floor), counting them in `dropped`.

Check how often the app compacts and with what floor (as of 2026-12-07 `rg compact_log`
finds no caller outside tests: confirm), and if branches would die within seconds of
normal editing, say so in the decision file and fix it here (they must last at least as
long as a redo chain does today).

### 4. Decision file

Write `docs/decisions/<lane>-undo-tree.md`: the in-memory model (tree per origin, seq,
current branch, how other origins' entries interleave), the API roles above, the limit
order, and what was found about `compact_log`. The sidecar card adds its own decision file
for the format.

## Tests

- `src/tests/undo_tree.rs` (declared from `src/tests/mod.rs`), proptest (regressions file
  `proptest-regressions/tests/undo_tree.txt` if proptest writes one):
  - single origin: random edits, undos, redos, `undo_to(random seq)`, `set_redo_branch`;
    after every op the text equals the text recorded when that state was made, and
    `text_at(seq)` for every node equals its recorded text without changing the buffer.
  - with another origin interleaved: reuse `ideal.rs`'s reference (a state is "the user's
    transactions on the path root→seq active"): `undo_to` either fails with Conflict and
    changes nothing (text, version, history_revision, undo_tree), or the active set is the
    path and the text passes ideal.rs's checks.
  - limits: with a small `set_history_limit`, abandoned leaves are dropped before any
    current-branch entry, history_bytes equals the sum over kept entries, no orphan node.
- `tests/undo_tree.rs` (public API): branch kept after undo + edit; seq/parent/time/size;
  save numbers on an abandoned node; `set_redo_branch` refused off the fork; `undo_to`
  conflict changes nothing.
- `crates/fe-editor/tests/undo_to.rs`: carets after `EditorModel::undo_to` match the last
  `undo`/`redo` step's; a conflict leaves text, carets and history_revision as they were.

## Out of scope

Persisting the tree (`undo_store.rs`, the `.undotree` sidecar: next card), vim keys and ex
commands (T2300), the panel (T2301), persisting other origins' history or save marks, any
UI.

## Known limits

- Importing a v1 record (`import_undo`) doesn't yet place save marks per origin. Saves made while another origin stayed at its root can drop off that root, and an imported node can list a save that `history_writes` doesn't report for it (review 89jt71 round 3 of rev 5, F5 and F6). Import is the next card's ground (T852, `.undotree` sidecar), so both are criteria there: C6.

## Implementation notes

- Model, API roles, limit order and the compact_log finding (no app caller;
  branches outlive main's redo chains) are in
  `docs/decisions/eprhndwna8-undo-tree.md`.
- `set_redo_branch` refuses with a new `BranchError::NotAChild` (message
  `buffer-redo-branch-not-a-child` in the ftl), not a new `UndoError` variant:
  `src/tests/ideal.rs:335` destructures `UndoError` irrefutably, and C4 keeps
  existing tests' assertions. `undo_to`, `text_at` and `undo_path` return
  `Ok(None)` for a state the tree doesn't have, as `undo` does with nothing to
  undo.
- Added `Buffer::undo_path` (the checked plan `undo_to` and
  `EditorModel::undo_to` share) and `UndoTree::redo` (the child redo takes
  now), which T2300 and T2301 will want.
- Reused: ideal.rs's `Ideal`, `UniqueChars`, `random_batch` and `keeps_order`
  for C2 (respecced `src/tests/ideal.rs` into scope to make them
  `pub(super)`: visibility only, no assertion changed); `tests/mod.rs`'s
  `disjoint_ranges`/`random_insert` for the single-origin sessions; `revert`
  for planning walks on a copy, as `undo`/`redo` check on one.
- `#[cfg(test)] Buffer::kept_entry_bytes` sums `entry_bytes` afresh so C5 can
  check `history_bytes`' running count.
- C8 (late set-aside transactions): the transaction stays at its history
  place (undo order as main) and becomes a child of the current state; trees
  with such a node are marked `late` and use tree-based current state,
  branch and redo rules (`current_seq`, `branch_flags`, `redo_pick`), and
  `parent_first()` order for trimming. A change made while undo has left a
  node applied under an undone parent records those nodes in
  `UndoNode::with` (shown by `UndoTree::state`). Save marks count the saved
  state's batches by ancestry (`batches_through`). Walks go by the tree
  (`Buffer::undo_node`/`redo_node`, which `EditorModel::undo_to` now steps
  with through a shared `history_step`), not by plain undo's order, which
  would conflict where the late transaction edited the newer one's text.
  `tests::undo_tree::late_transactions_keep_each_states_text` (proptest) mixes
  late transactions into random sessions. Tests:
  `tests::undo_tree::a_set_aside_transaction_keeps_undo_order`,
  `a_set_aside_transaction_keeps_save_marks`, and
  `a_change_made_between_keeps_its_text` for the in-between state. Their
  texts keep inserts apart because coincident inserts hit the existing
  conservative conflict rule. The round-2 integration test that pinned the
  moved order is gone.
