---
task_uid: "01ma0s4qnmkcqwagt4dazs4gkr"
task: "T2549"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1714

Findings of the review of T1714 that don't block the merge (below merge.block_severity):

- F1 medium extensions/plugins/todos/src/lib.rs:379: Cancelling a save-triggered scan after results exist requeues its files, and reopening the panel immediately starts that scan again. This contradicts the intended cancellation behavior. The cancellation test only exercises the initial scan, where results is None, so it misses this transition.
  fix: Track retry eligibility separately from pending files so showing the panel cannot restart cancelled work; allow Refresh or a subsequent save to resume it. Add coverage for cancelling an incremental scan and hiding/showing the panel.
  instances: extensions/plugins/todos/src/lib.rs:322, extensions/plugins/todos/src/lib.rs:379

- F2 medium extensions/plugins/todos/src/lib.rs:322: Failed or cancelled full scans lose their invalidation scope: files=None is flattened into an empty iterator in both error paths. For example, change keywords, cancel the resulting full scan, then save one file: only that file is refreshed, the failure indication clears, and all other rows retain the old keyword settings. self.settings already records the new settings, so another identical config reload cannot repair them.
  fix: Preserve pending.all when a full scan fails to start or finish, without automatically retrying cancelled work. Associate the recorded settings with successfully applied results, and test recovery after cancelling or failing a settings-triggered full scan.
  instances: extensions/plugins/todos/src/lib.rs:258, extensions/plugins/todos/src/lib.rs:283, extensions/plugins/todos/src/lib.rs:322

- F3 medium extensions/plugins/todos/src/lib.rs:571: An incremental batch stops when its newly scanned hits exceed MAX_ITEMS, but completion consumes the entire pending batch and updates only returned files. Saved files later in the batch are forgotten, including files whose TODOs were removed. Also, walk::one returns through ? before emitting its empty replacement when the cap leaves no room. Existing rows for these files therefore remain stale indefinitely.
  fix: Distinguish completed files from unprocessed files in the job result and retain unprocessed invalidations, or continue processing replacements while bounding retained hits. Ensure a capped file cannot silently retain its previous rows. Add a batch test exceeding MAX_ITEMS with a later file whose TODOs were removed.
  instances: extensions/plugins/todos/src/lib.rs:307, extensions/plugins/todos/src/lib.rs:571, extensions/plugins/todos/src/walk.rs:109, extensions/plugins/todos/src/walk.rs:157

- F4 medium extensions/plugins/todos/src/lib.rs:309: Incremental replacements enforce the global cap against obsolete entries from later files in the same batch. At 10,000 stored items, if an early file gains 100 items and a later file loses 100, the early replacement is truncated before the later replacement frees space. The final workspace fits the cap, but the panel permanently loses those 100 valid items.
  fix: Apply replacements as a batch: remove all affected old contributions before allocating the available capacity to their replacements, preserving IDs as appropriate. Test a batch that transfers items between files while the final total remains at MAX_ITEMS.
  instances: extensions/plugins/todos/src/lib.rs:309, extensions/plugins/todos/src/todos_core.rs:361

- F5 medium extensions/plugins/todos/src/todos_core.rs:78: Scan coordinates do not consistently match the editor's decoded text. The editor normalizes lone CR line endings, but this scanner splits only on LF: x\rTODO: example is reported on line 0 instead of line 1 and navigation selects the wrong place. The lossy UTF-8 decoder also differs from the editor's encoding detection, producing incorrect byte offsets for legacy-encoded text and treating UTF-16 text as binary.
  fix: Align decoding and newline normalization with the editor before calculating locations, reusing the existing text-decoding logic where feasible. Add navigation tests for lone-CR text and supported non-UTF-8 text.
  instances: extensions/plugins/todos/src/todos_core.rs:78, extensions/plugins/todos/src/walk.rs:172, extensions/plugins/todos/src/walk.rs:175

- F6 low extensions/plugins/todos/src/view.rs:39: The new Tree arena builder duplicates extensions/plugins/blocks/src/view.rs:42, including its add and text helpers. The existing builder could serve both plugins with a configurable root ID. Unlike the copied test harness and keyword scanner, this duplicate is not recorded in Implementation notes under the repository's out-of-scope sharing exception.
  fix: Share the builder when scope permits; otherwise record both builder locations and the required root-ID extension in Implementation notes, as the repository instructions require.
  instances: extensions/plugins/todos/src/view.rs:39

## Implementation notes

- F1, F2: `Pending` (now in `todos_core.rs`) holds what a cancelled or failed
  scan left until Refresh, a save or a settings change. The recorded settings
  are those of the last full scan that was applied. A cancelled scan's are kept
  apart, so a reload that changes nothing since doesn't restart it; after a
  failed one, any reload that differs from the applied results retries.
- F3, F4: a saved file past the cap no longer ends the batch, so each file gets
  a replacement; `Results::update` removes all of a batch's old items first.
- F5: `walk.rs` reads with `fe_text::Text::from_reader_detecting` (reused), the
  editor's decoding, and skips what the editor opens as binary (a NUL in the
  first 8 KiB without a UTF-16 mark, as `fe-workbench/src/loader.rs`
  `is_binary`). `todos.wasm` grows from 244 KB to 504 KB.
- F6, not shared (outside this task's scope): the flat-arena `Tree` builder is in
  `extensions/plugins/todos/src/view.rs:39` and
  `extensions/plugins/blocks/src/view.rs:42`. One builder for both guests needs
  the root node's id as a parameter (todos patches a tree rooted at `bar`), and
  blocks' `text` also takes `mono` and returns the index.
