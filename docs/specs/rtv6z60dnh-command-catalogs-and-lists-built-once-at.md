---
task_uid: "01ma5nxkjed3x6d6rtv6z60dnh"
task: "T2595"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-gpui tests commands::cache_tests::catalog_registries_are_built_once_per_locale and ::cached_catalog_answers_as_before pass"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::command_catalog_once::init_builds_the_command_list_once and ::the_shared_catalog_is_the_one_init_installs pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-gpui command_tests, keymap_tests and vim remap catalog tests pass unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "PERF.md § Startup records registry builds per launch and the app callback to window-and-renderer phase, before and after, over 5 warm file launches on the M3 Max (manual)"
    required: true
    manual: false
---

# Command catalogs and lists built once at launch: fe-gpui caches its registries per locale generation, fe-workbench init and fastedit's Config share one catalog and one list

## Problem

The command catalogs and lists are rebuilt several times at every launch, on
the main thread, from the same registries.

- `fe_workbench::command_catalog()` (crates/fe-workbench/src/lib.rs:614) is
  called twice: by `shipped` in crates/fastedit/src/config.rs:46 and by
  `fe_workbench::init` at lib.rs:522. Each call builds `registry_parts()`
  (lib.rs:673): the picker, search panel, commit box, project panel and status
  bar registries, plus `fe_gpui::commands::catalog_commands()` and
  `fe_gpui::commands::command_catalog()` (crates/fe-gpui/src/commands.rs:183 and
  :176), each of which calls `catalog()` (commands.rs:207).
- `fe_workbench::command_list()` (lib.rs:697) is called twice in a row, at
  lib.rs:518 and :524. Each builds the search panel, commit box, project panel
  and status bar registries again and calls `fe_gpui::commands::command_list()`
  (commands.rs:253).
- `catalog()` and fe-gpui's `command_list()` build the proposal, diff view,
  image viewer, hex viewer and app registries anew each time (each title a
  catalogue lookup), and clone every `CommandMeta` of the editor's and vim's.
  The editor's and vim's registries themselves are built once (thread-locals
  `EDITOR_COMMANDS`, commands.rs:52, and `VIM_COMMANDS`, vim.rs:530), so the
  "rebuilt 6-8 times" holds for the rest: fe-gpui's diff, image and hex
  registries 6 times (4 catalogs, 2 lists), the app registry 4 times, the
  workbench's panel registries 4 times, the picker registry twice.
- After launch, fe-gpui's vim path rebuilds them per call:
  `command_catalog()` at crates/fe-gpui/src/vim.rs:972 and :991,
  `command_list()` at vim.rs:953 and crates/fe-gpui/src/vim/which_key.rs:610.

## Change

1. fe-gpui: build `catalog()`'s registries and fe-gpui's `command_list()` once
   per thread and locale, and hand out shared copies. Cache them like
   `EDITOR_COMMANDS` (an `Rc` in a thread-local), keyed on
   `kiln_l10n::generation()`, so a locale switch rebuilds the titles and nothing
   else does. `command_catalog()`, `catalog_commands()` and `command_list()`
   keep their signatures and results.
2. fe-workbench: in `init` (lib.rs:518-524) build `command_list()` once and use
   it for `ListedCommands`, the palette and `fe_gpui::set_host_commands`; build
   the full catalog once and share it (an `Rc<dyn CommandCatalog>`, which kiln's
   `Config::catalog` takes as `impl CommandCatalog`, kiln-core's `impl
   CommandCatalog for Rc<C>`). Expose it so config.rs:46 uses the same one
   rather than building another, for example a `fe_workbench::shared_command_catalog()`
   that builds on first call per thread. `command_catalog()` and `command_list()`
   stay for their other callers (crash_notice.rs:229, plugin_host.rs:2265,
   in_place.rs:129, the tests).
3. Measure: count the registry builds in one launch before and after (a debug
   counter or a temporary log is fine for the measurement; don't commit a log
   line), and the app callback to "window and renderer created" phase of
   `--perf` over five warm file launches on the M3 Max, release. Record both in
   PERF.md § Startup.

This is a perf change, not a bugfix: results and titles stay the same.

## Tests

New file crates/fe-gpui/src/commands_cache_tests.rs, declared as `mod cache_tests` from
commands.rs like its other test modules (commands.rs:1053-1060):

- `catalog_registries_are_built_once_per_locale`: repeated
  `command_catalog()`, `catalog_commands()` and `command_list()` calls build the
  diff view's registry once; after `kiln_l10n::set_locales` with another
  locale's catalogue they build it once more and the titles follow the new
  locale.
- `cached_catalog_answers_as_before`: the cached catalog checks a known, an
  unknown and a bad-args command as a freshly built one does.

New file crates/fe-workbench/src/tests/command_catalog_once.rs, declared from
src/tests/mod.rs:

- `init_builds_the_command_list_once`: after `fe_workbench::init`,
  `ListedCommands` and fe-gpui's host commands hold the same list, built once.
- `the_shared_catalog_is_the_one_init_installs`: the catalog config.rs uses and
  the one `set_host_catalog` holds answer identically, and only one was built.

## Implementation notes

- Reused: `EDITOR_COMMANDS`' thread-local `Rc` pattern for the cached
  registries, `kiln_l10n::generation()` and its pseudo-locale (no fixture
  files), kiln-core's `impl CommandCatalog for Rc<C>`, and
  `fe_gpui::which_key::command_title` to read the host commands.
- `command_list()` clones from the cached registries, so there is no second
  cache for the list.
- Carried T2594 F1: `log_keymap_report` compares the keymap's `Arc` when the
  report is done and reports the newer keymap instead. Its test is in
  `config.rs`'s test module, `keymap_report_tests.rs` being outside the scope.
- To share: the run-this-test-in-its-own-process pattern, copied into
  `crates/fe-gpui/src/commands_cache_tests.rs` from
  `crates/fe-workbench/src/settings_editor_choices_tests.rs:117`
  (`in_own_process_of`, which also sets up config directories) could live in
  `fe-test-support`.
