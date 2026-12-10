---
task_uid: "01m9f4f9empfvkxpmn97ddn7z3"
task: "T897"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::code_search::built_on_first_start_only, ::watcher_batches_keep_it_current, ::root_change_starts_over and ::previews_read_only_the_hits_asked pass"
    required: true
    manual: false
  - id: "C2"
    text: "Nav's build, held batches and in-order apply live in live_index.rs and both indexes use it; nav's own tests (tests::nav, tests::nav_partial, tests::lsp_nav, tests::references_panel, peek_tests) pass unchanged"
    required: true
    manual: false
---

# fe-workbench: keep a CodeIndex per window, built on first use and kept current from watcher batches, through nav's index lifecycle made shared (Mac T2439)

# fe-workbench: keep a CodeIndex per window, built on first use and kept current from watcher batches, through nav's index lifecycle made shared

Part 5 of 7 of Ask the Codebase. This card puts card 03's `CodeIndex` on
the workbench beside the symbol index. It is built in the background the
first time something asks for it, and then kept current from the project
panel's watcher batches, held while it builds and applied in order. That
is exactly what `Nav` does for `SymbolIndex` today. Don't copy it: take
nav's lifecycle out into a shared, generic piece and run both indexes
through it. There is no UI here. Card 06 (the picker) and card 07 (the chat
tool) call `CodeSearch::start` and read the index.

## What `Nav` does today, which both indexes need

`crates/fe-workbench/src/nav.rs`:

- `Build::NotStarted(ready)` until the first nav command; `start`
  (`:273`) spawns the build and returns a `Receiver` that closes once the
  index exists (`:288-355`);
- the build runs `fe_nav::build` in the background, extending the index
  under its write lock batch by batch, and reports progress;
- `fs_changed` (`:369`) holds watcher batches while it builds, drops them
  before the index exists, and `apply_held` (`:383`) plans each batch
  under the lock and re-extracts outside it, one apply at a time, in
  order (`reextract`, `:429`);
- `set_root` (`:253`) cancels the build and starts over; `Drop` cancels.

## What to build

- **`crates/fe-workbench/src/live_index.rs` (new):** `LiveIndex<I:
  Incremental>`, holding the build state, the `Arc<RwLock<I>>`, the cancel
  flag, the held batches and the running apply, with `new(root)`,
  `start(cx) -> Option<Receiver<()>>`, `fs_changed`, `set_root`,
  `index() -> Option<&Arc<RwLock<I>>>`, `progress()`, and an
  `on_progress` callback for whoever shows progress. `Incremental` is a
  small trait, in the same file or in fe-nav, that `SymbolIndex` and
  `CodeIndex` both implement: `new(root)`, `build(root, options, cancel,
  sink)`, `extend`, `finish`, `plan`, `canonical_root`,
  `extract_all(root, paths, threads, cancel)`, `update`, `progress`.
- **`Nav` uses it.** `Nav`'s `build`, `index`, `cancel`, `held` and
  `applying` fields and their code go. What's nav-specific stays in
  `nav.rs`: adding the search provider when the index exists, telling the
  symbols picker about progress, and the test hooks (`builds`,
  `build_gate`), which move to `LiveIndex` if both need them. Behaviour,
  and every nav, symbols-picker and watcher test, stay unchanged. **If the
  extraction turns out bigger than the code-search state itself, stop and
  say so before going on.**
- **`crates/fe-workbench/src/code_search.rs` (new):** `CodeSearch {
  live: LiveIndex<CodeIndex> }` as a `Workbench` field beside `nav_state`
  (`workbench.rs:249`, built at `:767`, stored at `:916`):
  - `start(cx)` starts the build the first time and returns `Nav::start`'s
    kind of `ready` receiver;
  - `search(question, options, cancel) -> Task<CodeAnswer>` runs
    `CodeIndex::search` on the background executor under the read lock and
    copies out owned hits (`rel`, `rows`, `range`, `name`, `container`,
    `kind`, `matched`, `score`), plus `indexed: usize`, `complete: bool`
    and `capped: bool`;
  - `preview(root, hits, rows: usize) -> Task<Vec<Vec<String>>>` reads
    each hit's first `rows` non-blank lines from disk with
    `fe_project::open_file_under`, decoded as the editor loads it (reuse
    the read `fe_nav` exposes from card 01's `parse_file` if it is public,
    or `fe_buffer::Buffer::from_reader_detecting`). It reads only the hits
    asked for, never the whole result list.
- **Wiring:** `PanelEvent::FsChanged` (`workbench_root.rs:141`) also goes to
  `code_search.fs_changed`; `code_search.set_root` is called beside
  `nav_state.set_root` (`workbench_root.rs:323`); `lib.rs` declares the
  modules.
- No setting: nothing is built until card 06 or 07 calls `start`.

## Files

- `crates/fe-workbench/src/live_index.rs` (new)
- `crates/fe-workbench/src/code_search.rs` (new)
- `crates/fe-workbench/src/nav.rs`
- `crates/fe-workbench/src/workbench.rs`
- `crates/fe-workbench/src/workbench_root.rs`
- `crates/fe-workbench/src/lib.rs`
- `crates/fe-nav/src/lib.rs` (only if `Incremental` lives in fe-nav)
- `crates/fe-nav/src/index.rs` (only if `Incremental` lives in fe-nav)
- `crates/fe-nav/src/code_index.rs` (only if `Incremental` lives in
  fe-nav)
- `crates/fe-workbench/src/tests/code_search.rs` (new)
- `crates/fe-workbench/src/tests/mod.rs`

## Precedent

T107 "Go to definition and search workspace symbols in the workbench" and
T104 (watcher batches), whose code is `nav.rs` as it is now. For the
"extract a shared lifecycle, stop if bigger" rule, follow T2324's spec for
`line_marks.rs`.

## Reuse

- `Nav`'s lifecycle (`nav.rs:150-446`): extracted to `live_index.rs` and
  shared, not copied.
- `fe_project::open_file_under` and the loader's decoding for previews.
- The test hooks nav already has (`build_gate`, `builds`), so the tests can
  hold a build.

## Tests

`crates/fe-workbench/src/tests/code_search.rs` (new), declared from
`src/tests/mod.rs`:

- `built_on_first_start_only`: a workbench on a temp root builds nothing
  until `code_search.start`. After it, a search for a function's doc words
  finds it with `complete` set, and a second `start` builds nothing more.
- `watcher_batches_keep_it_current`: after a file is edited on disk and
  its watcher batch is delivered, the new function is found and the old
  one isn't. A batch delivered while the build is held (`build_gate`) is
  applied after it.
- `root_change_starts_over`: after `set_root` to another folder, no hit
  from the old root is returned.
- `previews_read_only_the_hits_asked`: `preview` gives each hit's first
  lines, decoded from a Latin-1 file as the editor shows it.
- The existing nav tests pass unchanged: `src/tests/nav.rs`,
  `src/tests/nav_partial.rs`, `src/tests/lsp_nav.rs`,
  `src/tests/references_panel.rs` and `peek_tests.rs`.

## Implementation notes

- The extraction was smaller than the code-search state, so it went ahead.
  `live_index.rs` holds `Nav`'s old build state, index, cancel flag, held
  batches and running apply, with the build (`spawn_build`), `fs_changed`,
  `apply_held` and `reextract` moved over unchanged but generic. Its
  `Incremental` trait lives there too, implemented for `SymbolIndex` and
  `CodeIndex` by forwarding to their inherent methods, so fe-nav is
  untouched (and so are T894's carried findings in `code_index.rs`).
- A `LiveIndex` finds itself on the workbench through an `Access` fn
  (`|workbench| &mut workbench.nav_state.live`), and takes two optional
  hooks: `on_created`, run once the index exists and before `start`'s
  receiver closes (nav adds its search provider there), and `on_progress`
  (nav tells the symbols picker and requeries it if it shows).
- Nav keeps what's its own: the search provider, the symbols picker's
  `indexing(Some(0))` when a build starts, `ignore_diagnostics::tree_changed`
  on each batch, and cancelling `goto` on drop. Its test hooks `builds` and
  `build_gate` stay as `Nav` fields so nav's tests are unchanged; `start`
  hands the gate to the `LiveIndex` and copies its build count back.
  `LiveIndex` has the same two hooks, which the code-search tests use.
- `CodeSearch::search` takes `CodeSearchOptions`, an owned copy of
  `fe_nav::SearchOptions` (limit, per-file, an `Arc` path filter) so it can
  go to the background executor; the cancel flag is an `Arc<AtomicBool>`.
- `CodeSearch::preview` reads with `fe_project::open_file_under` and
  `Buffer::from_reader_detecting` (fe-nav's loader read isn't public), each
  file once, files over 32 MiB skipped; it takes the hit's rows from its
  start, skipping blank lines, up to its end.
- `code_search.rs` allows dead code outside tests until cards 06 and 07
  call it.
