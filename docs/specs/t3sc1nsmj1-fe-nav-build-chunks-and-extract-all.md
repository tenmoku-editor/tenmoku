---
task_uid: "01m9eq259614mnnxt3sc1nsmj1"
task: "T891"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-nav tests builds_every_chunk_file, extract_all_chunks_in_order_and_cancelled and threads_one_and_many_agree pass"
    required: true
    manual: false
  - id: "C2"
    text: "build and extract_all keep their signatures; build.rs's private tests and every fe-nav test pass unchanged (cargo nextest run -p fe-nav)"
    required: true
    manual: false
---

# fe-nav: build_chunks and extract_all_chunks walk and parse the project for chunks on the symbol build's pipeline, made generic rather than copied (Mac T2436)

# fe-nav: build_chunks and extract_all_chunks walk and parse the project for chunks on the symbol build's pipeline, made generic

Part 2 of 7 of Ask the Codebase. This card makes fe-nav's parallel build
pipeline generic over what it extracts, so chunks (card 01) are built with
the same walk, workers, batching and cancel rules as symbols, not a second
copy. `build` and `extract_all` keep their signatures and behaviour. The
new `build_chunks` and `extract_all_chunks` are what card 03's `CodeIndex`
is built and kept current with. There is no visible change.

## What to build

`build_with` (`crates/fe-nav/src/build.rs:153`) is already generic over its
extract function, but tied to `FileSymbols`, and the walk thread filters
paths with `symbols_language` (`build.rs:34`, `walk` at `:198`).

- Make `build_with`, `Out` (`:301`), `extract_here` (`:227`),
  `extract_on_workers` (`:255`) and `walk` generic over the extracted type
  `T` and the walk's path predicate (`fn(&Path) -> bool`). `build`
  passes `FileSymbols`, `extract_in` and `symbols_language` as today.
  `BuildSummary::symbols` counts `T`'s items through a small private trait
  (`fn items(&self) -> usize`): symbols for `FileSymbols`, chunks for
  `FileChunks`.
- `pub fn build_chunks(root, options: &BuildOptions, cancel: Arc<AtomicBool>,
  sink: impl FnMut(Vec<FileChunks>)) -> BuildSummary`, with `extract_chunks`
  and card 01's chunk-language predicate (definitions or outline query).
- `pub struct ExtractedChunks { pub files: Vec<FileChunks>, pub failed:
  Vec<(PathBuf, Skipped)> }` and `pub fn extract_all_chunks(root, paths,
  threads, cancel) -> ExtractedChunks`, with `extract_all`'s worker loop
  (`:380-428`) made generic the same way, not copied.
- The module docs say which to call for what. They also say that a session
  using both navigation and Ask parses a file twice, and that this is a
  known cost (follow-up: one parse when both are wanted at once).

## Files

- `crates/fe-nav/src/build.rs`
- `crates/fe-nav/src/chunks.rs` (the chunk-language predicate made
  `pub(crate)`, if card 01 left it private)
- `crates/fe-nav/src/lib.rs`
- `crates/fe-nav/tests/build_chunks.rs` (new)

## Precedent

T103 (`build`, `extract_all`; read `build.rs` and its private tests at
`:432-564`).

## Reuse

The whole pipeline in `build.rs`, made generic. No new walker, queue,
thread pool or batcher.

## Tests (new file)

`crates/fe-nav/tests/build_chunks.rs` (a temp project):

- `builds_every_chunk_file`: a project of Rust, Python, markdown, an image
  and a `.gitignore`d folder. `build_chunks` hands the sink every Rust,
  Python and markdown file's chunks, in batches of at most
  `MAX_BATCH_FILES`, and nothing from the ignored folder. The summary's
  counts add up (`files_seen == files_indexed + skipped.total()`), and
  `symbols` is the chunk count.
- `extract_all_chunks_in_order_and_cancelled`: given paths are extracted in
  order, with a failure listed in `failed`; with `cancel` set first,
  both lists are empty.
- `threads_one_and_many_agree`: `threads: 1` and `threads: 4` give the
  same chunks.

`cargo nextest run -p fe-nav` passes with every existing test unchanged,
`build.rs`'s private tests included.

## Implementation notes

- Reused `build.rs`'s pipeline: `build_with`, `walk`, `Out`, `extract_here`,
  `extract_on_workers` and `extract_all`'s worker loop (now `extract_each`)
  are generic. The walk predicate comes from a private `Indexed` trait
  alongside `items()`, so `build_with`'s signature, and its private tests,
  are unchanged.
- The chunk predicate is `chunks::chunk_language` (`outline_supported`, which
  covers definitions queries). `extract_chunks_in` reads from an
  already-canonical root, as `extract_in` does.
- Carried T883 F2, F3, F5 fixed in `chunks.rs`, tested by its unit tests:
  attribute constructs are found in one forward, comment-aware pass with no
  row cutoff, bounded by a byte budget for brackets that never close.
