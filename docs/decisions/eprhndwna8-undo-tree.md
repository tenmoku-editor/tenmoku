# T851: fe-buffer keeps an undo tree in memory

Split from T2299. This card is the in-memory model; the vim keys (T2300), the
Undo Tree panel (T2301) and the `.undotree` sidecar build on it. A file
reopened from the undo store still comes back as one branch.

## The model

- **One tree per origin.** `Buffer::history` stays one `VecDeque` with every
  origin's entries interleaved in the order made. Each entry that changes
  something becomes a node of its origin's tree: `seq` (its change number),
  `parent` (the `seq` of the state it was made from, 0 for the root). An open
  transaction becomes a node at its first batch (from `edit` or
  `edit_in`), so empty transactions, which closing drops, use no number.
- **Undo order apart from node states (late nodes).** Undo takes
  transactions back in history order, as on main. A transaction set aside
  while still empty (`with_transaction_aside`) can get its first batch
  after newer transactions of its origin were made. It becomes a node then,
  a child of the current state like any new change (so every state made
  before keeps its text and saves), but stays where it was started in the
  history, so undo still takes the newer ones back first (T851 C8, the
  lead's call after review 89jt71). Such a tree is marked `late`: a node
  can come before its parent in the history, and undo can leave a node
  applied while its parent isn't, a text no state was made with. So:
  - the current state is the deepest node whose state is all applied
    (`current_seq`), not the newest applied entry;
  - the current branch is every applied entry plus the chosen undone
    entries hanging from it (`branch_flags`), and redo takes the most
    recently undone of those, as main's redo did; in a tree without late
    nodes that's the chosen child of the current state, as before;
  - a change made in such an in-between state lists the nodes applied off
    its parent's path in `UndoNode::with`; its state is its parent's, those
    and itself (`UndoTree::state`);
  - walks (`plan_walk`) go by the tree, not by plain undo's order: they
    undo the applied nodes the target state doesn't hold, last made first,
    then redo the ones it holds, first made first, through
    `Buffer::undo_node` / `redo_node` (which `EditorModel::undo_to` steps
    with). Undoing in history order would take `n` back from under `t`,
    which conflicts whenever `t` edited what `n` wrote; going back to `n`'s
    state undoes `t` alone. Without a late node it's the same path as
    before;
  - algorithms that took parents before children in history order take
    `parent_first()` order; a tree without late nodes keeps the quick
    paths (`current_seq`, trimming's prefix drop).
- **Change numbers** are nvim's: per origin, from 1 in the order made, never
  reused, even once the limit drops nodes (`UndoTree::last` keeps counting).
  State 0 is the root, before the oldest change kept; state `n` is the text
  with node `n` and its ancestors applied.
- **Current branch.** The applied entries of an origin are always the path
  from the root to its current state (undo takes the newest applied, redo
  reapplies a child of the current state). Beyond the current state, each
  undone entry carries a `chosen` flag: the child redo reapplies from its
  parent. Undo sets it on the entry it undoes; `set_redo_branch` sets it on
  one child and clears it on the rest. The current branch is the path plus
  the chain of chosen children from the current state: exactly what `undo`
  and `redo` walk, and what `history_times`, `history_writes`,
  `export_undo` and `redoable` (now the chain's length) count.
- **Branches, not discards.** `discard_redos` no longer deletes: a fresh
  batch from an origin clears `chosen` on its current state's redo child, so
  that chain becomes an abandoned branch hanging from the state it was
  undone to. A new change after an undo still leaves `redo` nothing (the new
  node has no children), as on main and as nvim's `<C-r>`. `edit_in` on an
  older applied entry abandons the redo chain the same way, where main
  discarded it.
- **Other origins** keep their entries where they are. Walking one origin's
  tree runs that origin's undos and redos only, in the history as it is, so
  the selective-undo and conflict rules are untouched: a step whose text a
  later edit of another origin changed fails with `UndoError::Conflict`.
  Redo across several origins (`redo(|_| true)`) still takes the most
  recently undone of the candidates, one per origin.
- **Save marks on nodes.** Each save's number goes on the node each origin
  was at (the newest applied transaction in the save's mark, with the
  `history_revision` of its snapshot), or on the origin's root (`UndoTree::root_saves`; an origin created later starts with
  the saves made before its first change). They stay on a node when its
  branch is abandoned; `history_writes` still lists only saves the current
  branch reaches, as before. A save's batch count covers the state saved:
  the transactions on its node's path and `with` states
  (`batches_through`), not those with a lower id, which a late node has; in
  a late tree the save names the current state's node, not the newest
  applied entry. A save made in an in-between state (no tree state) keeps
  main's answer: it names the newest applied entry and counts the batches
  of the transactions then applied (`OriginMark::between`), and it is marked
  on no node and not on the root. `history_writes` drops it once any of
  those transactions is off the current branch, not only the newest.
- **Change numbers across `import_undo`.** Importing rebuilds the trees
  from the record but keeps each origin's `last`, so numbers already given
  out (say before `compact_log` emptied the history) aren't reused; the
  import's own edit back to the record's base can skip one. The saves made
  at the text as it is when imported (the record's current state) go on
  that state's node (or the root, with nothing applied); a save at any
  other text is on no imported state, since the record doesn't say which
  text it had. Known limit (spec rev 6, review gxsh16 F5/F6; T852 C6):
  the import doesn't yet place saves per origin, so a save made while
  another origin stayed at its root can drop off that root, and
  `history_writes` keeps the save's old mark, not the imported node. A node records when it last gained a batch
  (`grown_at`: an open transaction, `edit_in`); a save whose snapshot is
  older than any growth on its node's path isn't at that state any more,
  so `undo_tree` leaves it off (a dropped ancestor's growth passes to the
  node re-hung in its place).

## API roles

- `Buffer::undo_tree(origin) -> UndoTree`: nodes by `seq` (parent,
  transaction, time, bytes inserted and removed applied forward, saves),
  `current`, `last`, `redo` (the child redo takes now), `root_saves`,
  `dropped`.
- `Buffer::text_at(origin, seq) -> Result<Option<Text>, UndoError>`: the
  state's text, worked out on a copy of the snapshot (no version, revision
  or event change). `Ok(None)` for a state the tree doesn't have.
- `Buffer::set_redo_branch(origin, child) -> Result<(), BranchError>`: at
  the current state, picks the branch redo takes; refused
  (`BranchError::NotAChild`) unless `child` is an undone child of the
  current state. No text change; bumps `history_revision`. The origin's
  next redo takes `child`, even in a late tree where another undone entry
  was undone more recently; the choice is kept per origin
  (`OriginTree::redo_next`) until that origin's own undo, redo or change,
  so other origins' edits and branch choices leave it (review cnwweb F6).
  T2300's `g-`/`g+` step with this and `undo`/`redo`.
- `Buffer::undo_path(origin, seq)` / `Buffer::undo_to(origin, seq)`: undo
  up to the common ancestor, then redo each node down to `seq`, making it
  its parent's redo branch (`undo_node`, `redo_node`). The whole walk is checked on a copy first
  (`plan_walk`, which `text_at` shares), so a conflict anywhere changes
  nothing, not even an open transaction: the walk closes it (as undo would)
  only once the check passes, and trims the history after the walk, so
  trimming can't drop a node on the path. `Buffer::begin_undo_to` is that
  check-then-close for a caller that steps itself (with `undo_node` and
  `redo_node`, each step a plain undo or redo of that node; `redo_node`
  also makes it its parent's redo branch), returning an `UndoWalk` that
  `Buffer::end_undo_to` takes once the steps are done, applying the limit
  then. Afterwards `undo` and `redo` walk the branch visited, as nvim's
  `:undo N`. `Ok(None)` for an unknown state (T2300's E830).
- `EditorModel::undo_to(seq)`: the model's origin, checked with
  `begin_undo_to` before it ends the run of typing, ended with
  `end_undo_to`, and stepped in between with `undo_node`/`redo_node`
  through the same caret handling as `EditorModel::undo`/`redo`
  (`history_step`), so carets, caret picks and redo selections are the
  last step's. T2301 calls this.

`set_redo_branch` refuses with a new `BranchError` rather than a new
`UndoError` variant: `src/tests/ideal.rs` destructures `UndoError` with an
irrefutable `let UndoError::Conflict(id) = error`, which a second variant
breaks. Its message is `buffer-redo-branch-not-a-child` in
`l10n/en-US/fe-buffer.ftl`.

## Limits

Abandoned branches are charged to `history_bytes` like any entry. Over the
limit, `trim_history`:

1. drops abandoned leaves, least recently made (lowest `seq`) first; a node
   whose children have all gone is a leaf then;
2. then, only once no abandoned node is left, drops the current branch's
   oldest entries exactly as main does (oldest by position, never the
   newest, nor the open, set-aside or kept transaction). A kept node whose
   parent goes hangs from that parent's parent, so the branch closes up
   (main's redo also stepped past a dropped redo; see
   `history_cap::dropped_transactions_cannot_be_undone_but_newer_ones_can`).
   When the root-side node goes, state 0 moves to after it and the root's
   save marks are cleared.

Because all abandoned nodes go before any current-branch entry, the current
branch keeps at least what main kept: main discarded the abandoned bytes at
once, and here they're the first to go. A per-origin `maybe_abandoned` flag
keeps step 2 on main's prefix-only walk when there's nothing abandoned, so
trimming a full history stays as cheap as before (`history_trim_cost`).

`compact_log` drops branch entries by the undone-entry rule (an entry with a
batch, applied or undone, below the floor), with what the tree can't keep
without them: an abandoned node's descendants, and abandoned branches
forking at or before a dropped current-branch node, since the state they
fork from is no longer reachable as it was. All of them count in
`UndoTree::dropped`. The `dropped` count save marks compare against counts
only current-branch drops, since main never had the abandoned entries to
drop, so `history_writes` answers as before.

No node is ever kept without its parent chain: every kept node's parent is
0 or a kept node. An abandoned node also goes with an undone `with` state
dropped. A late tree trims through `drop_entries` in parent-first order;
dropping an applied node whose parent stays keeps its effect in states made
without it, so that origin's save marks are forgotten (`settle_late`).

## compact_log in the app

As of 2026-12-07, `rg 'compact_log\('` finds no caller outside tests (the
only mention outside fe-buffer is `GhostText::version`'s doc comment). The
app never compacts, so nothing drops branches but the history limit (16 MiB
per origin by default), and that drops them only to make room. On main a
redo chain died at the next new change; here it outlives that until the
limit needs its bytes, so branches last at least as long as a redo chain
does on main. Nothing to fix here. A future caller compacting at a recent
floor would drop abandoned branches whose batches are below it, as it does
undone entries today.
