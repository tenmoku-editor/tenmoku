---
task_uid: "01m9kq15hvm2bcvc2gnjbxqr0e"
task: "T528"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-nav tests a_word_in_most_chunks_adds_no_hits_of_its_own, a_question_of_only_common_words_still_finds_chunks and the_name_boost_is_unchanged pass"
    required: true
    manual: false
  - id: "C2"
    text: "fe-nav's existing tests/code_index.rs and tests/code_index_watch.rs tests pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "Alternating base/head rounds of cargo bench -p fe-nav --bench nav -- \"code search\", compared by scripts/bench-compare.sh (fastest samples), show each of the three query cases at most 1/10 of base's fastest; the table and load average are in the decision file"
    required: true
    manual: false
---

# CodeIndex::search scores into dense per-chunk arrays, lets a word in most chunks add no hits of its own, and checks the name boost without allocating (Mac T2482)

# CodeIndex::search scores into dense per-chunk arrays, lets a word in most chunks add no hits of its own, and checks the name boost without allocating

Ask the Codebase tuning, 1 of 3 (after T2438). Card 2 compacts the
postings; card 3 re-measures and sets the budgets.

## Problem

T2438 measured `CodeIndex` (`crates/fe-nav/src/code_index.rs`, landed by
T2437 in `c8175a55f`) on fe-nav's 10,000-file nav corpus (300,001 chunks,
270,479 terms, 6,578,859 postings) and hit its stop rule. Fastest samples,
under a load average of 48 to 60 with swap in use (PERF.md § Code search):

| Case | Fastest | Limit |
|---|---|---|
| query, 3 words (`where do we update the frame`) | 570 ms | 20 ms |
| query, rare identifier (`rare_needle_fn`) | 710 ms | none |
| query, 8 words | 560 ms | none |

Load inflates these, but not by 28x. Read from the code (unprofiled):

- `search` (`code_index.rs:380`) accumulates into `HashMap<u32, (f32, u64)>`.
  `update` and `frame` are in every generated local function's doc comment,
  so the 3-word query inserts about 250,000 entries, twice.
- Before scoring each word it walks the whole list again just to count
  live postings (`:411`), even when no chunk is free.
- `rare_needle_fn` is searched as *rare_needle_fn*, *rare*, *needle* and
  *fn*, and *fn* is in nearly every chunk: its idf is about 0, so it adds
  nothing to the ranking, but it puts all 300,000 chunks through scoring and
  selection, and fills the 50 results with chunks that only say `fn`.
- Selection then runs `name_matches` (`:745`) for each distinct name among
  all scored chunks (about 300,000, as the local functions' names are
  unique). Each call allocates a lowercased copy, a `Vec<String>` of words and
  a `HashSet<String>`. It also keeps `passes`, `boosted` and `by_file`
  hash maps over the same 300,000.

## Change

All in `crates/fe-nav/src/code_index.rs`, `CodeIndex::search` and
`name_matches`. The public API (`SearchOptions`, `CodeHit`, the ordering of
hits) doesn't change.

1. **Dense scores.** Score into two arrays allocated per search and indexed
   by chunk id, `Vec<f32>` scores and `Vec<u64>` matched bits, sized
   `self.chunks.len()`. A chunk with no matched bits wasn't found. No hash
   map in scoring.
2. **Document frequency without a pass.** When `self.free_chunks == 0`
   every posting is live, so a word's `n` is its list's length. Count live
   postings only when some chunk is free.
3. **Common words add no hits of their own.** A query word is *common* when
   its live postings are more than half the live chunks and at least
   `COMMON_MIN_CHUNKS = 4096` (so small projects, and every existing test
   fixture, rank as before). Score the other words first. A common word
   then adds its BM25 term to chunks already found (matched bits not 0)
   and finds no new ones. If every query word is common, all are scored as
   today. Its matched bit is still set on the chunks it adds to, so
   `CodeHit::matched` still lists it there. The cancel checks stay as they
   are (before each word, every `CANCEL_EVERY` postings or candidates).
4. **Selection in chunk order, without maps.** A file's chunks have
   consecutive ids (`File::chunks`), so walk the score array in id order.
   Keep the file's best `per_file` in a small buffer that is cleared at
   each file boundary. Run `options.filter` once per file, at its first
   found chunk. Feed the survivors into the existing global `keep` heap of
   `limit`. The ordering stays score, then path, then row, then chunk.
5. **The name boost, cheaply.** `name_matches` allocates nothing: compare
   the name to each key in place (lowercase, skipping `_`), and walk the
   name's words with `terms`' splitting rules without collecting them.
   `terms::split_identifier` already yields `&str` parts. If it needs a
   variant that calls back per part instead of filling a `Vec`, change it
   in `terms.rs` and have `words_except` use the same one, rather than
   copying it into `code_index.rs`. Decide the boost at most once per name id per
   search. Decide it only for a chunk whose boosted score
   (`score * NAME_BOOST`) could enter its file's buffer. The rules don't
   change: every key is one of the name's words, or one key is the whole
   name.

Ranking changes only through 3: a chunk found only by common words is no
longer a hit while another word finds chunks. Scores of the chunks that are
hits don't change.

## Files

- `crates/fe-nav/src/code_index.rs`
- `crates/fe-nav/src/terms.rs` (only for the shared part walker in 5)
- `crates/fe-nav/tests/code_index_common_words.rs` (new)

## Reuse

The new test file uses `tests/common/mod.rs` (`project`, `write`, `built`,
`found`, `hit`), as `tests/code_index.rs` does. Measure with T2438's bench
cases and `scripts/bench-compare.sh`. Don't write a second harness.

## Tests

- New `crates/fe-nav/tests/code_index_common_words.rs`, on a generated
  project of at least 4,500 chunks (for example, 3 files of 1,500 one-line
  functions whose bodies all say `fn` and `value`, plus a few `rare_marker`
  ones):
  - `a_word_in_most_chunks_adds_no_hits_of_its_own`: `rare_marker fn` returns
    only the chunks with `rare_marker`, ranked as `rare_marker` alone ranks
    them, and each hit's `matched` holds both words.
  - `a_question_of_only_common_words_still_finds_chunks`: `fn value` returns
    `limit` hits, at most `per_file` from each file.
  - `the_name_boost_is_unchanged`: `retryRequest` boosts `retry_request` and
    `RetryRequest`, a key that is a whole name boosts it, and a name holding
    only some keys isn't boosted.
- The existing `tests/code_index.rs` and `tests/code_index_watch.rs` tests
  pass unchanged.
- Bench: build the base's and this card's `nav` bench binaries, then run
  `cargo bench -p fe-nav --bench nav -- "code search"` alternately from
  separate `CRITERION_HOME`s, at least 3 rounds each, with other lanes quiet
  where possible. Compare with `scripts/bench-compare.sh <base> <head>`, which
  compares fastest samples. Put its table, the load average and both runs'
  hit counts in the decision file. Expected on a quiet M3 Max: 3 words about
  5 to 15 ms, rare identifier under 5 ms, 8 words under 15 ms.

## Implementation notes

- **Reused:** `tests/common/mod.rs` (`project`, `write`, `built`, `found`,
  `hit`) for the new test file; T2438's `code search` bench cases and
  `scripts/bench-compare.sh` for the measurement, with no new harness;
  `keep` and `Candidate` for both the per-file buffer and the global heap.
- **terms.rs:** `split_identifier` calls back per part (no `Vec` of parts,
  no `Vec` of chars). A new `pieces` walker yields each identifier's whole
  form and parts in `words`' order; `words_except` and `name_matches` both
  use it. `push`'s rule is `kept`, shared the same way. `fold` is now
  `fold_split` (the folded word is always a prefix of the input plus `""`
  or `"y"`) and a `Cow` around it, so `name_matches` folds into its scratch
  without allocating. That last change goes a little past "only for the
  shared part walker", but without it `name_matches` would allocate per
  folded part, or copy the fold rules into `code_index.rs`.
- **Scores don't change, to the bit:** when a common word is in the query,
  a first pass only marks the other words' bits. Then every word is scored
  in the query's order, the common ones only on marked chunks, so each
  chunk's `f32` sum is added up in the same order as before.
- **"Every query word is common"** is read as "no other word finds a chunk",
  following the spec's "while another word finds chunks". So `fn value
  zzqx_nowhere`, where the only other word is in no chunk, still finds
  chunks (pinned in `a_question_of_only_common_words_still_finds_chunks`).
- **Boost decisions:** a chunk's boost is decided only when its boosted
  candidate could enter both its file's buffer and the global heap. The
  global check is safe because the heap's worst only gets better: anything
  the chunk could push out of its file's buffer is worse still. Decisions
  are cached by name id in a dense `Vec` grown on demand, not a map.
- **Byte pre-check:** in the 3-word bench nothing gets boosted, so the
  global heap's bar never rises past an unboosted score, and every one of
  about 230,000 found chunks needed a decision (about 45 ms). For an ASCII
  name, `name_matches` now rules the name out from its bytes first. A key
  can only be one of its words if the name has the key's bytes (minus a
  final *y*, which folding adds: `retries` gives *retry*). A key can only
  be the whole name if it is as long as the name without underscores.
  Names that pass go through the full walk. `the_name_boost_is_unchanged`
  covers the *y* case with `retries_queue`.
