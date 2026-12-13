---
task_uid: "01m9m229xa5x9hc4xctcp4amsa"
task: "T531"
rev: 1
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-nav tests postings::tests::round_trips_ids_and_frequencies, ::retain_keeps_order_and_gaps and ::renumber_drops_and_shifts pass, and tests/code_index.rs (one lowered approx_bytes floor) and tests/code_index_watch.rs pass"
    required: true
    manual: false
  - id: "C2"
    text: "The nav bench's 'code index:' line shows approx_bytes \u003c= 80 MB, with files, chunks, terms and postings equal to base's"
    required: true
    manual: false
  - id: "C3"
    text: "scripts/bench-compare.sh over alternating base/head rounds of cargo bench -p fe-nav --bench nav -- \"code search\" shows no case more than 15% slower by fastest sample; stats lines and table in the decision file"
    required: true
    manual: false
---

# CodeIndex stores each word's postings as delta-encoded varints and trims its collections when the build finishes, halving its memory on the nav corpus (Mac T2483)

# CodeIndex stores each word's postings as delta-encoded varints and trims its collections when the build finishes, halving its memory on the nav corpus

Ask the Codebase tuning, 2 of 3. Follows card 1 (search), which changes
the same loops. Card 3 re-measures and sets the budgets.

## Problem

T2438 measured `CodeIndex` (`crates/fe-nav/src/code_index.rs`) on the
10,000-file nav corpus. `approx_bytes` was 157.5 MB, against the 63.5 MB the
symbol index takes on the same corpus. The peak RSS grew by 146 to 173 MB.
The corpus gives 300,001 chunks, 270,479 terms and 6,578,859 postings.
Estimated from the code:

- **Postings, about 75 MB.** `Posting = (u32, u16)` (`:155`) is 8 bytes with
  padding, which is 52.6 MB at length. `posting_bytes` counts capacity, and
  `Vec` doubling leaves an average of about a third more. About 250,000 of
  the terms are unique identifiers (`local_{ix}_{n}`) with one posting each,
  held in a 4-slot (32-byte) allocation.
- **Slack in the large vectors, about 20 MB.** `chunks` (32-byte `Record`s),
  `lengths` and the outer `postings` vector grew past 262,144 entries, so
  they sit at 524,288 capacity. `Names` (`index.rs:107`) is the same.
- **Fixed, about 45 MB.** `Names` for about 280,000 distinct chunk names
  (about 25 to 30 MB), the term map (`HashMap<Box<str>, u32>`, about
  15 MB with its strings) and the records themselves (10 MB).

A posting list is always in increasing chunk order. `insert` hands out
chunk ids at the end of `self.chunks` (`:567`), each chunk adds a word
once, and `reclaim` renumbers keeping the order (`:667`). So the ids
delta-encode well: a common word's gaps are mostly 1.

## Change

1. **A compact posting list.** Add a private module
   `crates/fe-nav/src/postings.rs` with `PostingList`. It holds the
   postings in one `Vec<u8>`: each posting is the gap from the previous
   chunk id (the first is the id itself), then the weighted frequency, both
   as LEB128 varints. It keeps the last id and the count beside the bytes.
   - `push(chunk, frequency)`: `debug_assert!` that the id is greater than
     the last one.
   - `iter()`: yields `(u32, u16)`.
   - `len()`.
   - `retain(|chunk| …)` and `renumber(&[u32])` for the sweep and the
     reclaim, both decoding and re-encoding.
   - `shrink_to_fit()` and `heap_bytes()`.

   Frequencies stay exact (the `u16`, saturating as today), so no score
   changes.
2. **CodeIndex uses it.** `postings: Vec<PostingList>`. `push_posting`,
   `reclaim` and `search` go through its methods. `search` reads card 1's
   live count from `len()` when no chunk is free. `posting_bytes` sums
   `heap_bytes()`, and `approx_bytes` counts `size_of::<PostingList>()` per
   term.
3. **Trim when the build finishes.** `CodeIndex::finish` shrinks `chunks`,
   `lengths`, `files`, `by_rel`, `terms`, the outer `postings` and each list,
   and the names. Add `Names::shrink_to_fit` in `index.rs` for the names:
   `strings`, `ids`, `refs` and `free`. `SymbolIndex` may call it too, but
   that's not this card. Watcher updates after `finish` grow them again as
   needed.

Not in this card:

- Moving the path's words (about 7 per chunk, so roughly 2 million of the
  postings) to per-file postings. It changes how BM25F combines fields, so
  it needs its own card if 2 isn't enough.
- A per-chunk cap on body words. Chunks are windows of at most 60 rows, and
  the corpus's chunks are 4-line functions, so a cap wouldn't change these
  numbers.

## Files

- `crates/fe-nav/src/postings.rs` (new, with its unit tests)
- `crates/fe-nav/src/lib.rs` (`mod postings;`)
- `crates/fe-nav/src/code_index.rs`
- `crates/fe-nav/src/index.rs` (`Names::shrink_to_fit` only)
- `crates/fe-nav/tests/code_index.rs` (one assertion, below)

## Reuse

Measure with T2438's bench (`cargo bench -p fe-nav --bench nav -- "code
search"`, which prints `CodeIndex::stats()` and the peak RSS in a child
process) and `scripts/bench-compare.sh`.

## Tests

- `postings::tests` in `postings.rs`:
  - `round_trips_ids_and_frequencies`: gaps of 1, of 127 and 128 (the
    varint boundary), and `u32::MAX - 1`; frequencies 1 and `u16::MAX`.
  - `retain_keeps_order_and_gaps`.
  - `renumber_drops_and_shifts`.
- `stats_count_files_chunks_and_bytes` (`tests/code_index.rs:342`) asserts
  `approx_bytes > postings * 8 + chunks * 28`, the old 8-byte posting. Lower
  it to `postings * 2 + chunks * 28`: every posting is at least a 1-byte gap
  and a 1-byte frequency. Leave the rest of the file as it is. The other
  `tests/code_index.rs` tests (including `capped_index_stops_adding`) and
  `tests/code_index_watch.rs` (sweeps and reclaims) pass unchanged.
- Bench: the `code index:` line shows the same files, chunks, terms and
  postings as the base, and `approx_bytes` at most 80 MB. Expected about 70
  to 78 MB. Then A/B as card 1 did: alternate rounds of the base's and this
  card's binaries, and compare with `scripts/bench-compare.sh` at its
  default 15% threshold. The decision file holds the stats lines (both
  sides, with peak RSS) and the table.

## Implementation notes

- **Reused:** `Names` (`index.rs`) gains `shrink_to_fit` for its four
  collections; T2438's `code search` bench (its `code index:` stats line
  and peak RSS child process) and `scripts/bench-compare.sh` for the
  measurement, with no new harness; the counting-allocator pattern of
  `tests/scip_references_memory.rs` for the name boost's allocation test.
- **`PostingList`** (`postings.rs`) is `{ bytes: Vec<u8>, last: u32, len:
  u32 }`, 32 bytes a term against `Vec`'s 24. `retain` and `renumber` share
  one `rewrite` that re-encodes in place: the ids kept stay in order and
  come no further apart, so a posting's new gap is at most the old gaps
  since the last one kept, and its varint fits in the bytes already read.
  `DROPPED` (`u32::MAX`, the same value as `code_index.rs`'s `NONE`) marks
  a chunk `renumber` drops. Past the spec's list: `encoded_bytes()`, so
  `reclaim` keeps its "shrink when less than half full" rule, and
  `Iter::seek` (below). `iter()` decodes a one-byte gap and a one-byte
  frequency in one step, its common case, and longer varints out of line.
- **Two speed changes beyond the spec, which C3 called for.** With only
  the spec's items, the A/B (3 alternating rounds) gave, by fastest
  sample: 3 words 14.68 ms → 20.59 ms (+40%), 8 words 3.71 → 4.43 ms
  (+20%), rare identifier 445 → 826 µs (+86%). Phase timing (a probe,
  since removed) put the cause in two places:
  - *The name boost's pre-check read every name.* In the 3-word case the
    selection decides about 230,000 names, and reading each `Arc<str>` is
    a cache miss. The miss got dearer here (13.7 → 19 ms of selection, the
    same code): the names sit among the posting lists' allocations, whose
    sizes changed. Trimming wasn't the cause (the same with it off), nor
    the `lowercase_into` change. Now `CodeIndex` keeps each name's shape
    (`name_shapes: Vec<u64>` by name id, set in `CodeIndex::intern`): the
    classes of its lowercased bytes (a bit each for a-z and 0-9, 12 shared
    by the rest) and its length without underscores. `could_match` is
    the T528 pre-check on that word, exactly as sound: it can only let
    more names through to the full walk, never fewer. This costs about
    2.2 MB (8 bytes a name), counted in `approx_bytes`, and takes the
    3-word query's selection to about 5 ms.
  - *A common word's list decoded every posting* where it only adds to
    the few chunks the other words found (the rare identifier's *fn*:
    270,000 postings for 6 chunks). While the chunks found are at most a
    64th of the shortest common list, their ids are kept (sorted after),
    and each common list skips to them with `Iter::seek`, which steps over
    four one-byte postings at once, summing their gaps with one multiply.
    `a_common_word_scores_found_chunks_alike_when_few_or_many`
    (`tests/code_index.rs`) checks that a common word adds the same score
    to the same chunk by either path. Scores are summed in the same order
    as before, so they don't change.
  - A batched decoder (four postings per 8-byte word, through a
    `try_for_each` closure) was tried for the scoring loops and was slower
    than the plain iterator (3-word scoring 1.7 → 3.4 ms), so it was
    dropped.
- **A capped index isn't trimmed.** Trimming one at `finish` drops its
  `approx_bytes` below the limit, so watcher updates would add files past
  where the build stopped, and `capped_index_stops_adding` ("Nothing more
  goes in") failed. The spec has that test pass unchanged, so `finish`
  trims only an index that isn't capped; a capped one is at its limit
  anyway.
- **Watcher growth after `finish`:** the first chunk added after the trim
  doubles `chunks` and `lengths` (300,001 to about 600,000 slots on the
  nav corpus, about 11 MB); likewise the outer `postings` on a new word.
  The spec accepts this ("Watcher updates after `finish` grow them again
  as needed"); card 3 may want to measure it.
- **T528 F1 (carried), the name boost's allocations:** `lowercase_into`
  now lowers a non-ASCII text char by char (`char::to_lowercase`) into the
  scratch instead of through `str::to_lowercase`. The two differ only on a
  capital sigma, which `str::to_lowercase` lowers to *ς* at the end of a
  word by Unicode properties std keeps private. Both forms are two bytes,
  and `terms::kept` and `terms::fold_split` only look at lengths and ASCII
  endings, so the form only matters when a key holds a small sigma: for
  those questions a text with a capital sigma still goes through
  `str::to_lowercase`, the one path that allocates. The scratch starts at
  64 bytes, so it grows at most a few times a search. The regression is in
  `tests/code_index.rs` (`name_boost_allocates_nothing`, ASCII and Unicode
  questions and names, and `name_boost_lowers_a_final_sigma_as_std_does`)
  through a `#[doc(hidden)] CodeIndex::name_boost(question)` hook, as
  `with_max_bytes` is exposed for tests: fe-nav's sources may not contain
  `unsafe` (`fe_nav_has_no_unsafe`), so the counting allocator can't be a
  unit test.
- **`tests/code_index.rs`** gets three tests and the counting allocator
  beyond the spec's one assertion (the two above and the skip test); its
  existing tests are unchanged. `tests/code_index_common_words.rs` would
  be the skip test's natural home, but it's outside the scope.
- **Measurement:** `docs/decisions/xctcp4amsa-code-index-postings.md`.
