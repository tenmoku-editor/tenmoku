---
task_uid: "01m9eq17y4gs5w2gn3dk5jty2k"
task: "T889"
rev: 5
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-structural test nested_argument_added_is_the_only_novel_token passes: foo(bar(1), 2) vs foo(bar(1, 3), 2) has only the comma and 3 novel; every other atom and delimiter matched"
    required: true
    manual: false
  - id: "C2"
    text: "fe-structural tests renamed_identifier_is_one_novel_atom_each_side, statement_inserted_mid_block_keeps_neighbours_matched and comment_reworded_is_replaced_not_novel pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-structural tests graph_limit_falls_back and deadline_falls_back pass: max_vertices 50 gives Fallback::GraphLimit; an out_of_time turning true gives Fallback::OutOfTime"
    required: true
    manual: false
  - id: "C4"
    text: "fe-structural test large_region_stays_cheap passes: two 2,000-row Rust files with 40 scattered edits diff without fallback in under 2 s in a debug build"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-structural passes with sd-01's diff_unchanged tests unchanged"
    required: true
    manual: false
---

# Syntax diff model II: Dijkstra over syntax nodes matches changed regions token by token, bounded by a vertex limit and a deadline, falling back to the line diff (Mac T2424)

# fe-structural diff II: Dijkstra over syntax nodes, bounded, with a fallback

Part 2 of the syntax-aware diff (design-structural-diff.md). sd-01 reports every
atom of a region the unchanged pre-pass couldn't match as novel. This card
replaces that with difftastic's shortest-path search over pairs of syntax
positions, so a changed region is matched token by token: in `foo(bar(1), 2)` vs
`foo(bar(1, 3), 2)` only `3` and its `,` are novel, not the whole call. The search
is bounded by a vertex count and the caller's deadline; past either it returns
`Fallback::GraphLimit` / `Fallback::OutOfTime` so the caller shows the line diff.

## What to build

`crates/fe-structural/src/diff/dijkstra.rs` (new) and `graph.rs` (new), called
from `diff/mod.rs` for each region the pre-pass left (a run of unmatched siblings
on each side, inside matched delimiters), not for the whole file.

- **Vertex**: (left position, right position, stack of list pairs entered
  together), positions being the next unvisited node in each side's pre-order
  walk of the region. Vertices live in an arena (`Vec`), deduplicated by a hash
  map keyed on (positions, stack id); the stack is a persistent linked list
  (arena indices), as difftastic's is.
- **Edges and costs** (difftastic's; constants in one place so sd-04 can tune
  them):
  - unchanged node (equal hashes, atom or whole list): `1 + min(40, depth difference)`
  - enter unchanged delimiters (both lists' delimiters equal): `100 + min(40, depth difference)`
  - replaced comment (both atoms are comments): `150 + (100 - similarity%)`,
    similarity by a bounded edit distance on the text
  - novel atom on the left / right: `300`
  - enter a novel list on the left / right (its delimiters novel, children walked): `300`
  - leaving a list pops the stack when both sides are at a list end together.
- **Search**: Dijkstra with `std::collections::BinaryHeap` (min by cost),
  predecessor indices in the arena; the route back gives, per edge, matched pairs
  or novel ranges. Every 4,096 vertices popped, call `out_of_time`; past
  `limits.max_vertices` vertices created, stop with `GraphLimit`.
- The pre-pass's matches and the search's results merge into the one
  `SyntaxDiff` (sorted, disjoint).

Adapted difftastic code keeps its MIT header and adds a `THIRD_PARTY.md` row (if
sd-01 already added the row, extend it with these files).

## Files

- `crates/fe-structural/src/diff/mod.rs`
- `crates/fe-structural/src/diff/dijkstra.rs`, `graph.rs` (new)
- `crates/fe-structural/tests/diff_dijkstra.rs` (new)
- `THIRD_PARTY.md`

## Precedent

sd-01 (this module). T712 (691c7fa6d) for a per-file deadline in fe-structural
(`ScanOptions` deadline passed down as `out_of_time`).

## Reuse

sd-01's arena, hashes and region split; don't walk the tree-sitter tree again.
No heap crate: `BinaryHeap` is enough at these sizes (sd-04 measures).

## Tests (`crates/fe-structural/tests/diff_dijkstra.rs`)

- `nested_argument_added_is_the_only_novel_token`: the `foo(bar(1), 2)` example:
  right novel is exactly `, 3`'s tokens; `foo`, `bar`, `1`, `2` and every
  delimiter matched.
- `renamed_identifier_is_one_novel_atom_each_side`: `let total = a + b;` vs
  `let sum = a + b;`.
- `statement_inserted_mid_block_keeps_neighbours_matched`: a JS function with a
  statement added between two others.
- `comment_reworded_is_replaced_not_novel`: two comments differing by one word
  are paired in `SyntaxDiff::replaced`. Both stay in `novel`, because sd-01's
  contract (C5) keeps `matched` for equal atoms only.
- `graph_limit_falls_back`: `max_vertices: 50` on two different 40-statement
  functions gives `Err(Fallback::GraphLimit)`.
- `deadline_falls_back`: an `out_of_time` that turns true after its first call
  gives `Err(Fallback::OutOfTime)`.
- `large_region_stays_cheap`: two 2,000-row Rust files with 40 scattered edits
  finish without fallback and under 2 s in a debug build (keep sizes small; see
  the imara Histogram note in the design).

`cargo nextest run -p fe-structural` passes with sd-01's tests unchanged.

## Lead decision, rev 5 (12-14)

Review F2 found that this spec's comment test (reworded comments in `matched`)
contradicted C5 (sd-01's tests and `matched` contract unchanged). C5 stands: a
reworded comment pair goes in `SyntaxDiff::replaced`, with both comments in
`novel`, as built. C2's `comment_reworded_is_replaced_not_novel` checks that.
F1 (the banded edit distance clears whole rows) is fixed in scope.

## Implementation notes

- Reused: sd-01's lowered arena (`syntax::Lowered`, node hashes, `AtomKind`)
  and its pre-pass. The pre-pass's sticky `out_of_time` wrapper and its
  `Clock` (ask every 4,096 units) moved from `unchanged.rs` to `mod.rs` so the
  search shares them; so did listing a node's atoms (`atoms`), which the
  search's unchanged edges use too. Nothing walks the tree-sitter tree again:
  `graph::Tree` links a region's nodes from the arena.
- Scope: `unchanged.rs` was added by respec. The pre-pass's opening-up step
  (sd-01's way of lining up code wrapped in a new block) is gone: a replaced
  run that isn't lists paired one to one is now a `Region` handed back to
  `mod.rs`, which runs `dijkstra::diff_region` on each. The search's
  one-sided list entry does what opening up did, so `Item::Open/Close`,
  `open_up` and the size heuristic went too. sd-01's `diff_unchanged.rs` is
  unchanged and passes, including `wrapped_in_if_is_novel_at_the_wrapper`.
- Graph (`graph.rs`): a vertex is (left position, right position, stack id) in
  a `Vec` arena, deduplicated by a hash map on exactly that. The stack is a
  persistent linked list in its own arena, hash-consed (equal stacks get the
  same id), with difftastic's two entries: lists entered together (left
  together) and lists entered on one side alone since the last joint entry
  (each side leaves its own). Leaving is free and eager, as difftastic's
  `pop_all_parents`. Unlike difftastic, which compares only the top of the
  stack and keeps two stacks per position pair, vertices are told apart by
  their whole stack, as the spec says.
- Costs (`Edge::cost`, all in one place): unchanged `1 + min(40, depth
  difference)`, enter together `100 + min(40, …)`, replaced comment
  `150 + (100 - similarity%)`, novel atom or list entered alone `300`. Depth is
  counted from the region's top; both sides' tops sit at the same depth (the
  pre-pass descends both sides together), so the difference is the
  tree's. No punctuation penalty or replaced-string edge (difftastic has
  both; not in the spec). Equal subtrees offer only the unchanged edge
  (entering them together is never cheaper).
- Similarity: Levenshtein on chars after taking off the common prefix and
  suffix, banded to 256 edits (`O(256 · len)`); past the band the differing
  middles count as wholly different. Ticks the clock per row.
- Search (`dijkstra.rs`): `BinaryHeap<Reverse<(distance, vertex)>>`,
  predecessor index and edge stored on each arena entry, a popped vertex
  marked done. The clock is ticked per vertex popped (so asked every 4,096).
  `Limits::max_vertices` counts vertices made across all of a diff's regions
  (the start included); past it, `GraphLimit`. Its doc says so.
- Search keys are hashed with a small Fx-style `WordHasher` (`graph.rs`):
  SipHash was most of the search's time. A 40-statement rewrite (571 nodes a
  side, one region) makes 868k vertices: 0.71 s → 0.48 s in release, 2.6 s →
  1.9 s in debug. `large_region_stays_cheap` takes ~0.2 s in debug. sd-04
  measures further; a whole-function rewrite past ~45 statements reaches the
  default 1M limit and falls back.
- **Reworded comments (C2 vs C5).** The spec's test says the two comments go
  in `matched` and neither in `novel`; sd-01's `changed_comment_is_one_atom`,
  which C5 keeps unchanged and passing, says a changed comment is one novel
  atom each side, and its `check_invariants` requires every `matched` pair to
  have equal text (the documented `SyntaxDiff::matched` contract: a consumer
  would show a reworded comment as unchanged). Both can't hold. Kept C5 and
  the contract: a new `SyntaxDiff::replaced` lists the paired comments
  (sorted, same order both sides; difftastic's `ReplacedComment`, reported
  when ≥ 21 % alike as difftastic does), and each stays one novel atom. The
  test keeps C2's name, `comment_reworded_is_replaced_not_novel`, and asserts
  the pair is in `replaced`, out of `matched`, and nothing else is novel.
- Tests: the spec's examples for C1 and the JS insertion are fully handled by
  the pre-pass (the lists pair up), so `renamed_identifier…` and
  `statement_inserted…` add a case each the pre-pass can't pair
  (`let total = …; total` vs `return …;`) that goes through the search.
  `graph_limit_falls_back` also checks a limit each side lowers under (2,000)
  but the search passes; `deadline_falls_back` also stops at asks the search
  makes. Unit tests: the vertex limit is exact (`made` passes, `made - 1`
  doesn't), the clock is asked while popping, banded distance, similarity,
  and stack hash-consing.
- Test helpers: `diff_dijkstra.rs` has its own `check_invariants`, `texts`
  and `uncovered`, like `diff_unchanged.rs:21`, `:43`, `:48`, which C5 keeps
  unchanged. Follow-up: move both files' helpers into a
  `tests/support/diff.rs`.
- T880's carried findings on `unchanged.rs` (inherited with the scope):
  - F2: nothing is charged to the clock for a whole sequence up front any
    more. Hashing, the prefix/suffix scans, the anchor scans, `increasing`,
    the pairing check and every copy into the work stack or a region
    (`copied`) tick as they go, in chunks of at most 4,096. The final sorts
    (and the anchor sort) are `sort_by_key` in `mod.rs`: runs of 4,096
    sorted, then merged pairwise with a tick per item. The search's route
    walk-back ticks too. Tests: `diff::tests::sort_by_key_is_stable_and_asks_as_it_merges`
    and `diff::unchanged::tests::the_clock_is_asked_inside_a_windowed_diff`
    (stops at every ask of a 6,144-statement windowed diff).
  - F3: a run past 2,048 items with no item unique on both sides is now
    diffed a window at a time (`windowed`): an LCS of 2,048 items a side from
    where the last window stopped, the matches in its first half kept, the
    window reaching both ends kept whole. This matters more now: before, that
    run went to the search whole and would hit the vertex limit. Test:
    `a_long_repeated_sequence_shifted_by_one_keeps_its_lcs` (2,200
    alternating `a();`/`b();` shifted by one: one statement novel a side).
  - The Myers hunk walk is shared by `sequence` and `windowed` (`lcs` gives the
    matched pairs, `keep` matches them and hands the stretches between them to
    `replaced`).
- Third party: both new files keep difftastic's MIT header (commit
  `73772cae1be347af12d8628220679253bab589d8`). The `THIRD_PARTY.md` row and
  the `NOTICE` entry (`crates/fastedit/tests/notice.rs` requires one per
  source) were added once T873's claim on `THIRD_PARTY.md` let the respec
  through (two rows, graph.rs and dijkstra.rs; `mod.rs`'s module doc was
  reworded so it no longer reads as an "adapted from" header itself).
- Review round 1:
  - F1 (high): `banded_distance` cleared its whole row each iteration, which
    is quadratic in comment length. It now resets only the cells just outside
    the band (`next[low - 1]`, `next[high + 1]`), the only ones the next row
    reads besides the band. It also stops early once a whole row is past the
    band. Regressions:
    - `diff::graph::tests::long_comments_differing_at_both_ends_cost_the_band_not_the_length`:
      200,000-char comments with the first and last chars changed. In a debug
      build this takes 43 s with whole rows cleared and 2.7 s now.
    - `banded_distance_matches_the_full_table_within_the_band` checks the
      banded table against a full one, so stale cells can't leak in.
  - The sweep of graph.rs and dijkstra.rs found two other unticked loops:
    - `Graph::leave_lists` popped a deep nest's lists with no tick. It now
      takes the clock and ticks each list it leaves. `start()` builds its
      vertex directly, as nothing is entered yet.
    - `similarity`'s char collection and prefix/suffix trims are linear in
      the comment and now tick for it.

    Every other loop already ticks: per vertex popped, per route step, per
    tree node and per atom in `collect`. The neighbour loop is bounded by
    its four edges.
  - F2 (medium) is disputed: the lead's rev-5 decision keeps C5, as built.
