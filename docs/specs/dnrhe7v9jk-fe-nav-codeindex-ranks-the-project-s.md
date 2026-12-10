---
task_uid: "01m9f4eyet8rag8hdnrhe7v9jk"
task: "T894"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-nav test questions_find_their_definitions passes: each of the six questions in the spec ranks its expected chunk in the top 3, and the identifier retryRequest ranks retry_request first"
    required: true
    manual: false
  - id: "C2"
    text: "fe-nav tests one_file_gives_at_most_three, filter_and_limit, stats_count_files_chunks_and_bytes and capped_index_stops_adding pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-nav test binary code_index_watch passes: an edited file's new function is found and its old one isn't, a deleted file's chunks never return (also when deleted mid-extraction), and a batch planned during the build waits for finish"
    required: true
    manual: false
  - id: "C4"
    text: "SymbolIndex's file-set upkeep is shared through file_set.rs, not copied; cargo nextest run -p fe-nav passes with tests/index.rs and tests/watch.rs unchanged"
    required: true
    manual: false
---

# fe-nav: CodeIndex ranks the project's code chunks for a question by BM25, built in the background and kept current from watcher batches (Mac T2437)

# fe-nav: CodeIndex ranks the project's code chunks for a question by BM25, built in the background and kept current from watcher batches

Part 3 of 7 of Ask the Codebase. This card adds `CodeIndex`: every chunk
of the project (card 01's `extract_chunks`), indexed by its words and ranked
for a question with BM25F. It is built with card 02's `build_chunks`
and kept current from watcher batches exactly as `SymbolIndex` is (`plan`,
then `extract_all_chunks` without the lock, then `update`). It is GPUI-free
and nothing calls it yet. Card 05 puts it on the workbench; cards 06 and
07 query it; card 04 measures it.

## What to build

### `crates/fe-nav/src/code_index.rs` (new): `CodeIndex`

Shaped like `SymbolIndex` (`index.rs:56`) so card 05 can drive both the same
way: `new(root)`, `root()`, `canonical_root()`, `extend(Vec<FileChunks>)`
(the build's sink), `finish() -> Reindex`, `plan(&[FsChange]) -> Reindex`,
`update(ExtractedChunks)`, `is_complete()`, `progress() -> (usize, bool)`,
and `stats() -> CodeIndexStats { files, chunks, terms, postings,
approx_bytes, capped }`.

- **Shared file-set upkeep.** `SymbolIndex` keeps a `FinderIndex` as its file
  set (`index.rs:74-86`), and its private `reindex` turns a `FileSetDelta`
  into the files to extract again (the changed ones whose language
  qualifies, and whose length or mtime differs, `index.rs:298-322`). Move
  that into a private `crates/fe-nav/src/file_set.rs`, parameterised by the
  language predicate and a "what did I index for this file" lookup, and
  have both indexes use it. `SymbolIndex`'s behaviour and its tests
  (`tests/index.rs`, `tests/watch.rs`) stay unchanged.
- **Storage** (no chunk text is kept):
  - files: `rel`, `len`, `modified`, and the file's chunk-id range;
  - chunks: a fixed record `{ file: u32, start: u32, end: u32, row: u32,
    end_row: u32, name: u32 /*name id or NONE*/, container: u32, kind }`;
  - terms: a `HashMap<Box<str>, u32>` to term ids, and per term a
    `Vec<(u32 chunk, u16 weighted tf)>` posting list. Each chunk adds each
    distinct term once, with its frequency per field folded into one
    weighted tf (below). Chunk lengths, weighted the same way, go in a
    `Vec<u32>` for BM25's length normalisation.
  - Freed file and chunk ids are reused, as `SymbolIndex` reuses file ids
    (`free_files`). A removed file's postings are dropped lazily: a posting
    whose chunk is free is skipped and swept when a term's list is next
    written.
- **Fields and weights** (BM25F-style, one combined tf): name words ×3,
  doc-comment words ×2, container words and the file's path words (each
  path component through `terms::words`, so `crates/fe-lsp/src/retry.rs`
  gives *lsp* and *retry*) ×1.5, body words ×1, from card 01's
  `Chunk::words`. The index keeps no text.
- **`pub fn search(&self, question: &str, options: &SearchOptions) ->
  Vec<CodeHit>`**:
  - `terms::query_words`; BM25 (k1 = 1.2, b = 0.75) summed over the
    query's terms, idf `ln(1 + (N - n + 0.5) / (n + 0.5))`;
  - +50% for a chunk whose name's words contain every query word, or whose
    whole name equals a query word;
  - top-k by a bounded heap, ties broken by path and then row;
  - at most `per_file` hits from one file among the results (default 3);
  - `SearchOptions { limit (default 50), per_file (3), filter:
    Option<&(dyn Fn(&Path) -> bool + Sync)> /* keeps only the paths it
    passes, applied before the limit and the per-file cap */, cancel:
    Option<&AtomicBool> }`. No glob matcher here: the chat tool (card 07)
    passes `agent_tools`' `Glob` and deny list as the filter;
  - `CodeHit { rel: &Path, rows: Range<u32>, range: Range<usize>, name:
    Option<&str>, container: Option<&str>, kind: ChunkKind, score: f32,
    matched: Vec<String> /* the query words it matched, for highlighting
    */ }`.
- **Cap**: past `MAX_BYTES` (256 MB of `approx_bytes`), `extend` and
  `update` stop adding files, and `stats().capped` says so. Results still
  come from what was indexed.
- It is `Send + Sync`, shared behind an `RwLock` and queried while a
  build extends it, as `SymbolIndex` is.

## Files

- `crates/fe-nav/src/code_index.rs` (new)
- `crates/fe-nav/src/file_set.rs` (new; moved out of `index.rs`)
- `crates/fe-nav/src/index.rs` (uses `file_set.rs`)
- `crates/fe-nav/src/lib.rs`
- `crates/fe-nav/tests/code_index.rs` (new)
- `crates/fe-nav/tests/code_index_watch.rs` (new)

## Precedent

T103 (`SymbolIndex` and `build`) and T104 "Keep the fe-nav symbol index
current from project watcher batches". `SymbolIndex::plan`/`update` and
`tests/watch.rs` are the model for the watch tests: copy their shape, not
their helpers. If a helper is needed by both test files, put it in
`tests/common/mod.rs`, or reuse `tests/watch.rs`'s.

## Reuse

- `build_chunks` / `extract_all_chunks` (card 02) to build and re-extract.
- `SymbolIndex`'s file-set upkeep (`index.rs:74-86`, `:298-352`): moved to
  `file_set.rs` and shared.
- `FinderIndex::apply` / `finish` for the file set
  (`crates/fe-project/src/finder.rs`).
- `terms::words` / `query_words` (card 01) on both sides.

## Tests (new files)

- `crates/fe-nav/tests/code_index.rs` (a temp project of about 10 small
  Rust, Python and markdown files written by the test):
  - `questions_find_their_definitions`: each of these lands its expected
    chunk in the top 3:
    - "where do we retry LSP requests?" → `fn retry_request` in
      `lsp/client.rs`, whose doc says "Retries a request the server
      cancelled";
    - "parse config file" → `def load_settings` documented "Parses the
      config file";
    - "how are tabs closed" → `fn close_tab`;
    - "backoff delay" → the long function whose 150th row mentions
      `backoff_delay`, found through its window;
    - "installation" → the markdown section `## Installation`;
    - `retryRequest` typed as an identifier → `fn retry_request`, ranked
      first.
  - `one_file_gives_at_most_three`: a file with 10 matching functions gives
    3 of the top 10 when other files match too.
  - `filter_and_limit`: a filter passing only `.py` paths gives only
    Python hits, even when Rust chunks score higher, and `limit: 2` gives 2.
  - `stats_count_files_chunks_and_bytes`, and `capped_index_stops_adding`
    (with the cap lowered through a `#[doc(hidden)] with_max_bytes` test
    hook).
- `crates/fe-nav/tests/code_index_watch.rs`: built with `build_chunks`,
  then changed through `plan` + `extract_all_chunks` + `update`:
  - an edited file's new function is found and its old one isn't;
  - a deleted file's chunks are never returned;
  - a file deleted while it was being extracted doesn't come back (the
    `SymbolIndex::update` rule);
  - a batch planned during the build is held until `finish`.
- `cargo nextest run -p fe-nav` passes with every existing test unchanged.

## Implementation notes

- **Reused / shared.** `SymbolIndex`'s `FileSet` (the `FinderIndex`
  wrapper), `Reindex`, `disk_state` and the bodies of its private
  `reindex` and of `update`'s "failed or no longer in the set" sorting moved
  to `src/file_set.rs` as `FileSet::reindex` (parameterised by the indexed
  `by_rel` map, a file-state lookup and the language predicate) and
  `FileSet::admit`; both indexes call them. `index.rs`'s `Names` interner
  is `pub(crate)` and holds `CodeIndex`'s chunk names and containers too;
  its memory estimate moved into `Names::approx_bytes`, used by both
  `stats()`. `build_chunks` / `extract_all_chunks`, `terms::words` /
  `query_words` and `chunk_language` as they were.
- **Freed chunk ids.** A free chunk id can't be handed to a new chunk while
  any term list still holds a posting for it (a list not yet swept would
  credit the new chunk with the old one's words), and with no text kept the
  index can't tell which lists those are. So postings of free chunks are
  skipped and swept when a list is next written (once per `extend`), and
  the ids themselves are reclaimed together once at least 4096 are free and
  they're a quarter of all ids (or no chunk is live): every list is swept,
  live chunks renumbered in order (a file's range stays consecutive), and
  words left with no postings dropped from the term map, freeing their ids
  for reuse. File ids are reused at once, as in `SymbolIndex`.
- **Name boost.** "Name's words contain every query word / whole name
  equals a query word" compares words with underscores removed, so the
  typed identifier `retryRequest` (query word *retryrequest*) meets
  `retry_request` (name word *retry_request*).
- `MAX_BYTES` is the associated const `CodeIndex::MAX_BYTES`; the size
  estimate is kept incrementally so the cap check before each file is O(1).
- `SearchOptions { limit: 0 | per_file: 0 }` gives nothing; a cancelled
  search returns nothing (checked before each query word and every 4096
  steps); at most 64 query words are scored.
- Test helpers both new test binaries use (temp project, `write`, a
  finished `build_chunks` index, hit lists) are in `tests/common/mod.rs`
  (scope added by respec).
