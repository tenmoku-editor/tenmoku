# Undo tree store: a `.undotree` sidecar beside the v1 `.undo` (T852)

Persistent undo (`editor.persistent_undo`) keeps a file's undo history in
`UndoStore` between opens. Since T851 that history is a tree: an undo then a
new change keeps the redos as an abandoned branch. This card makes those
branches survive closing and reopening a file. It doesn't change the v1
`.undo` record that 0.4.0-preview.1 already writes and reads.

Code: `crates/fe-buffer/src/undo_store.rs` (the files),
`crates/fe-buffer/src/buffer.rs` (`Buffer::export_undo`, `import_undo`).
Tests: `crates/fe-buffer/tests/undo_tree_store.rs`, with a v1 fixture from
the base build in `crates/fe-buffer/tests/fixtures/undo_v1/`.

## Two files per record

```text
<dir>/<key>.undo       v1, unchanged: the current branch
<dir>/<key>.undotree   only when the tree holds more than one branch of text changes
```

`<key>.undo` is exactly what an old build writes and reads: magic
`feundo\0\n`, `VERSION` 1, the owner path, the text's hash and length, the
entries (applied, then the redo chain), and a checksum. It holds the current
branch of the user's tree, as `export_undo` always took it, so its bytes for
a given history are the base build's (`v1_record_is_unchanged` compares them
with the fixture). Nothing is appended to it. An old build deletes a `.undo`
it can't decode, and its decoder refuses trailing bytes.

`UndoRecord` gains `tree: Option<UndoTreeRecord>`: the user's undo tree
whole, standing apart from the entries (review round 2, F5). It is `None`
when the entries hold everything, meaning one branch of text changes made in
order. That holds even after a walk away and back, or a transaction set aside
that still left the nodes in order. Then no `.undotree` is written. Otherwise it is `Some`. That covers a
tree with abandoned branches, a line-ending step, or a late node
(`UndoNode::with`). It holds:

- `last`: the last change number given out.
- `line_ending`: the root's line ending.
- `unwind`: batches that take the text now to the root's. These are empty
  when undoing the applied nodes, newest first, by their own batches gets
  there. That is always so, except in a late tree.
- `nodes`, in history order. Each node has:
  - `seq`: its own number.
  - `parent`: its real parent, or 0 for the record's root.
  - `with`: its `with` list.
  - its time.
  - `undone`: 0 if applied, otherwise its rank in the order the nodes were
    undone.
  - `chosen`: the buffer's own redo flag.
  - `batches`: its edits, as redo applies them from the state the node was
    made from. Empty for a line-ending step.
  - `line_ending`: `Some((before, after))` when the node switches the line
    ending. That is a line-ending step, or a backup restore whose backup's
    line ending differs from the file's (rev 4, F7).

A node's state is its parent's state, plus its `with` nodes, plus itself, as
in `UndoNode`. The node was made from that state minus itself, and `change`
and `line_ending` are what it did there. The `.undo`'s entries play no part
in the tree. They
are still the v1 record for an old build, and the fallback.

## The `.undotree` format

All integers are little-endian u64 unless noted.

```text
magic        "feundot\n"           8 bytes, its own
version      u32 = 1
owner        len + bytes           the same owner path as the .undo
link         u64                   the .undo's checksum (its last 8 bytes)
last         u64
line ending  u8                    0 LF, 1 CRLF: the root's
unwind       batches
node count   u64
nodes        seq, parent, with (count, then seqs), at_unix_ms, undone,
             chosen (u8 0/1), line ending (u8 0 none, or 1 then
             before and after, u8 each), batches
             batches: count, then each batch's edit count, then each edit's
             start, old text (len + bytes), new text (len + bytes), as in .undo
checksum     u64                   the store's hash of everything before it
```

`MAX_FILE_LEN` applies to each file. A tree that would be longer isn't
written; the `.undo` is written alone.

## Read rule

`UndoStore::read` reads the `.undo` as before. A record of another file whose
key is the same, or of an unknown version, is `None`. A corrupt one is removed
under the lock if it's unchanged. If the `.undo` reads, the `.undotree` is the
record's tree only if:

1. it decodes, magic and checksum included,
2. its version is one this build knows,
3. its owner path is the file's,
4. its link equals the current `.undo`'s checksum, and
5. it is a tree (`UndoTreeRecord::fits`):
   - nodes are numbered apart, none 0 and none after `last`;
   - each node's parent and `with` nodes are lower-numbered kept nodes, or
     the root;
   - each node has something to do;
   - the undone ranks run 1, 2, 3 … with no gaps;
   - only undone nodes are chosen.

Otherwise the record has no tree, and `import_undo` makes the entries one
branch numbered 1..n. Import does a further check (below). Each failure is handled this way:

- A tree of an unknown version is ignored and left alone.
- A corrupt tree is removed under the store's lock, only if it's still the
  bytes that didn't read.
- A stale, mismatched or other file's tree is ignored and left alone. The next
  write replaces it.
- A `.undotree` with no `.undo` is no record. `prune` removes it.

## Write order

`UndoStore::write` writes both temporary files unlocked:
`.<key>.undo.<pid>-<n>.tmp`, and `.<key>.undotree.<pid>-<n>.tmp` when the
record has a tree. Then, under the store's lock, it renames the `.undotree`
first and the `.undo` second. A crash or failure between the two renames
leaves a tree whose link doesn't match the `.undo` on disk, so read ignores
it. A record without a tree removes the file's own `.undotree` under the same
lock, unless the tree is of an unknown version or another file's. Then no
stale tree outlives a write.

`remove` decides on both files under the lock, each as the `.undo` always
was: one of another file or of an unknown version stays. `prune` treats the
`.undo` files as before and counts only them. A `.undotree` goes only when
its `.undo` is gone at the end of the prune. Its own age doesn't count: after
a downgrade an old build can rewrite the `.undo` to the same bytes while the
tree, still linked to them, gets older (review F3). Its crash temporaries go
after an hour, like the `.undo`'s.

## Caps

The tree holds at most `MAX_ENTRIES` nodes and `MAX_BYTES` of edits in all,
`unwind` included. A line-ending step counts as a node with no bytes.

The `.undo` is chosen as the base build chooses it, with its own
`MAX_ENTRIES` and `MAX_BYTES`, so it stays byte-identical whatever
line-ending steps the history has (rev 4, F6). The tree is then filled in
this order:

1. The `.undo`'s entries, whatever room they take, with the other text
   changes between them. On the applied side that is every applied text
   change from the `.undo`'s oldest entry on. On the redo side it is the
   redo chain up to the `.undo`'s last entry. These are at most the
   `.undo`'s own, so they fit, and the tree never lacks an entry the
   `.undo` has.
2. The rest of the redo chain, then the applied nodes, newest first, line-
   ending steps among them. A text change that doesn't fit stops each run;
   a line-ending step that doesn't fit is left out, and the run goes on.
3. The other nodes, newest made first. Each comes with the nodes its state
   needs (parent and `with`) that aren't kept yet, and only if they all fit.
   So the oldest are dropped first, and no node is kept without its parent.

A line-ending step left out changes no text, so it isn't part of the
record's root. What hung from it hangs from its parent instead (or that
one's, if it went too), and each kept node's line-ending switch is worked
out again from the line ending its new state has. A step that no longer
switches anything is left out as well. So under more line-ending steps than
the room left, the oldest steps go and the `.undo`'s entries stay.

A history whose current branch changes no text has a record even though its
`.undo` has no entries, as long as its tree holds something: a line-ending
step, or an abandoned branch (rev 4, F1). An old build reads that `.undo` as
no history.

The applied text changes left out (the oldest) are the record's root, as the text
before the first entry is the `.undo`'s. A node hanging from one of them hangs
from the record's root. A node is kept only if its state equals the root's
nodes plus its own kept ones. So a branch that forks further back than the
root can't be held, and is left out. With nothing cut, the root is the tree's
own root, and every node keeps its own parent.

Each node's change is worked out on a copy of the text. The copy is walked to
the state the node was made from, then the node is redone. The walk goes from
the previous node's state, or from the text as it is if that walk meets a
conflict, as `text_at` walks. An undone node that still doesn't redo is left
out, with what needs it. If an applied node doesn't redo, the tree is left
out, and the record is the `.undo` alone.

## Import

`import_undo` checks the entries as before; entries that don't apply are
still `Invalid`.

Next it tries the tree on a scratch buffer, which holds the tree's root text
and line ending. The root text comes from `unwind`, or from undoing the
applied nodes by their own batches. The scratch run goes like this:

1. It makes each node in number order. It first walks to the node's made-from
   state with `undo_node` / `redo_node`, newest undone first and oldest redone
   first, as `undo_to` steps. Then it applies the edits in a transaction,
   each edit's old text matching. A pure line-ending step goes through
   `change_line_ending` instead. A node with both, a restore, gets its line
   ending switch on the transaction, which undo and redo then set as they do
   a step's. The line ending before must be the buffer's.
2. It walks to the applied set.
3. It gives each node its parent, `with`, time, chosen flag and undone rank,
   and sorts the history into the recorded order. Then it marks the tree late
   if any node has `with` nodes or is out of number order.

The tree is used only if the scratch buffer ends at the text and line ending
the buffer has. Otherwise the tree is left out and the entries are imported as
one branch numbered 1..n, so the `.undo`'s history isn't lost (review F4). The
store can't check this, since it has no text. The entries go through the same
rebuild, as a one-branch tree.

After a reopen, every node kept has its number, parent, `with`, time and text
(`text_at`) as before. The current state, the redo target and the line ending
are the same, and so is the order `u` and `<C-r>` take. In a late tree, the
undo order is the history's, so undo takes back a newer node from under an
older one as it did. Exported again, it's the same tree.

Numbers start after any the buffer already gave out. A v1 record imported
into a fresh buffer gets 1..n. Before this card, the edit that takes the text
back to the record's start consumed number 1.

Save marks aren't persisted, as in v1. Two fixes from T851's review land
here:

- **F5:** import resets only the user's tree. Other origins' trees, and the
  saves on their roots, stay as they were.
- **F6:** saves made at the text as it is go on the user's current node, or
  its root. Their history marks are re-taken from the rebuilt history, so
  `history_writes` reports them at that node's transaction, and drops them
  once the node is abandoned.

### Limits

- When the caps cut the applied side, nodes hanging from a node that was
  cut hang from the record's root. Branches from further back are dropped.
- A rebuilt restore is an ordinary node that switches the line ending. The
  buffer's own restore bookkeeping isn't recreated: the dirty flag that
  comes from having unsaved restored changes, and the encoding.

## Upgrade (0.4.0-preview.1 → this build)

A v1 `.undo` with no `.undotree` loads as a one-branch tree numbered 1..n,
with the same texts after each undo and redo as before. Nothing is lost.
Reading writes nothing. The tree file first appears when the tree has more
than the entries hold and the history is next written.

## Downgrade (this build → 0.4.0-preview.1 or older)

- The old build reads the `.undo`. That file is the current branch exactly as
  the old build would have written it, so `u` and `<C-r>` history is intact.
- The old build doesn't know `.undotree`. Its `is_record_name` wants `.undo`,
  so it never reads, prunes or deletes the tree. Its temp sweep may delete a
  stale `.<key>.undotree.*.tmp` older than an hour, which is harmless.
- If the old build writes a new `.undo`, the tree's link no longer matches.
  On the next upgrade that newer `.undo` is what's read, as one branch.
  Abandoned branches made before the downgrade are dropped then. Nothing on
  the current line is lost. The stale tree is replaced or removed on the next
  write.
- If the old build rewrites a byte-identical `.undo` (the same history), the
  link still matches and the tree still applies: it was written for that
  same text and history.
