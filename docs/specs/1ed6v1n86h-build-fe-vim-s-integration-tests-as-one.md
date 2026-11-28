---
task_uid: "01m8gwqesxeqehjj1ed6v1n86h"
task: "T468"
rev: 1
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-vim builds two integration-test executables: `cargo test -p fe-vim --no-run` prints Executable lines for tests/it.rs and tests/alone/pattern_build_memory.rs and none for the old per-file names"
    required: true
    manual: false
  - id: "C2"
    text: "Every fe-vim integration test still exists: the sorted `\u003cbinary\u003e::\u003ctest\u003e` list from `cargo nextest list -p fe-vim --run-ignored all --message-format json` at the base equals the candidate's it-binary names (minus it_lists_every_test_file) plus pattern_build_memory's one test (529 at drafting, 4 ignored)"
    required: true
    manual: false
  - id: "C3"
    text: "`cargo nextest run -p fe-vim` passes, each test in its own process; `cargo clippy -p fe-vim --all-targets -- -D warnings` and fmt are clean"
    required: true
    manual: false
  - id: "C4"
    text: "Adding crates/fe-vim/tests/zz_new.rs, edited into no other file, makes its test appear in `cargo nextest list -p fe-vim`; removing it removes it; it_lists_every_test_file fails when the built list and tests/ disagree"
    required: true
    manual: false
  - id: "C5"
    text: "`cargo nextest list -p fe-vim --profile ci` leaves out the same fe-vim tests as at the base (the 10 integration tests, now as \u003cfile\u003e::\u003ctest\u003e in both .config/nextest.toml lists, and the 2 insert::keys lib tests); no bare fe-vim integration test name remains in .config/nextest.toml, TESTING.md or the recorder commands in tests/oracle.rs and tests/visual_oracle.rs"
    required: true
    manual: false
  - id: "C6"
    text: "TESTING.md's one-binary paragraph covers fe-vim: ids are \u003cfile\u003e::\u003ctest\u003e, a new test is a new file, pattern_build_memory has its own binary for its global allocator, and nextest is the runner because search::set_time_limit is process-wide"
    required: true
    manual: false
  - id: "C7"
    text: "The report gives, before and after: the total size of fe-vim's test executables, the du of the target dir and the deps executable count, and the seconds a tests/corpus/*.toml edit now costs to rebuild (build script rerun plus fe-vim lib rebuild)"
    required: true
    manual: false
---

# Build fe-vim's integration tests as one binary, tests/it.rs, with kiln's generated module list, so CI's check job and lanes stop filling the disk

Problem. Cargo links each `crates/fe-vim/tests/*.rs` into its own executable: 171 files today
(plus `tests/support/` and `tests/corpus/`, which aren't test targets), each a static copy of
fe-vim (78k lines), fe-editor, fe-buffer, fe-text and regex. GitHub CI's macOS `check` job runs out
of runner disk linking them (`ld: write() failed, errno=28`, since 8db3bc675); T2192 frees runner
disk as a stop-gap. Every lane, gate and regression build on the Mac holds the same pile. The lasting
fix is the one T1234 (2a88af9d1) made for kiln-shell: one integration-test binary, `tests/it.rs`,
with a generated module list.

Mechanism (decided; reuse, no new dependency, so nothing for deny.toml / THIRD_PARTY.md):
- `crates/fe-vim/Cargo.toml`: `autotests = false`, `build = "build.rs"`,
  `[[test]] name = "it" path = "tests/it.rs"`, and one more `[[test]]` for the allocator test below.
- `crates/fe-vim/build.rs` (new, 3 lines like kiln-shell's): `include!("../../kiln/scripts/it_mods.rs");`.
  Reuse kiln's generator unchanged (fastedit already depends on kiln by path; kiln never on
  fastedit). It lists only top-level `tests/*.rs`, so `tests/support/` and `tests/corpus/` stay out.
  Don't copy or extend it; if it truly can't serve fe-vim, block and say why.
- `crates/fe-vim/tests/it.rs`: as kiln-shell's — `include!(concat!(env!("OUT_DIR"), "/it_mods.rs"));`,
  `mod support;` once, and the `it_lists_every_test_file` guard test.
- The 67 files with `mod support;` change it to `use crate::support;` (tests/support/mod.rs gets one
  copy). Test files otherwise stay where they are, so history and scope globs hold. A test's id
  becomes `<file>::<test>` (was bare `<test>`).

Traps checked at drafting (origin/main 5624be176):
- No GPUI `actions!`, `#[kiln::command]` or inventory registration in fe-vim's tests (fe-vim has no
  GPUI dependency; kiln-l10n's `inventory::submit!` is in fe-vim's lib, linked once either way). No
  `#[path]`, `crate::` paths, `macro_rules!`, `pub` items (`unreachable_pub`), `CARGO_BIN_EXE_*`,
  `current_exe`, `set_var` or `set_current_dir` in the tests; no file stem clashes with a dependency
  crate name; no crate-only inner attributes (yank_ranges.rs's `#![allow(..)]` is fine in a module).
  `include_str!` paths in l10n.rs stay relative to their file, so they still resolve.
- `tests/pattern_build_memory.rs` installs a `#[global_allocator]` that counts every allocation and
  asserts peak growth: in `it` it would be the allocator for every fe-vim test. Move it to
  `tests/alone/pattern_build_memory.rs` (a subdirectory, so it_mods doesn't list it) with its own
  `[[test]] name = "pattern_build_memory"`. Its test id stays `composing_leaves_stop_at_the_compiled_budget`.
- `fe_vim::search::set_time_limit` is process-wide (an atomic); 12 files set it, some to
  `Duration::ZERO` (insert_completion_oracle.rs) or 1 ms (find_replace.rs), guarded only by per-file
  `LIMIT`/`LIMITS` mutexes or not at all. The call/work limits, regex-call and tag-work counters are
  thread-local, so they're safe. Under nextest each test is its own process (the default; don't add
  `test-threads`/grouping that changes it), so this is safe in the gate and CI. Under
  `cargo test -p fe-vim --test it` (one process) a ZERO limit in one file would interrupt another
  file's searches. Don't rework the locks: TESTING.md says nextest is fe-vim's runner and why.
- The oracle recorder (`oracle.rs`'s ignored `record_*_with_neovim`, `tests/support/oracle.lua`) uses
  a scratch dir keyed by process id and reads `CARGO_MANIFEST_DIR` at run time: unaffected. Its doc
  comments' commands (`-E 'test(=record_corpus_with_neovim)'` in oracle.rs ×3, visual_oracle.rs ×1)
  must gain the `oracle::`/`visual_oracle::` prefix.
- `.config/nextest.toml` names ten fe-vim integration tests bare, twice (`[[profile.default.overrides]]`
  slow-timeout and `[profile.ci]` default-filter): caret_window.rs ×6, replace_regional.rs ×2,
  virtual_replace_oracle.rs, virtual_replace_breaks_oracle.rs. Bare `test(=name)` stops matching once
  they're `<file>::name`, so they'd silently drop out of the slow set and run in every gate. Prefix
  each; the two `insert::keys::tests::*` entries are lib tests and don't change.
- No open task's criteria or regression_tests name a fe-vim integration test (checked all 177 open
  tasks); `regatta.toml`'s `test_one` (`test(={test})`) and `scripts/paddock-check.sh`'s
  `binary_id($bin)` are generic. CI's `cargo nextest run --workspace --profile ci` needs no change.
- Cost to state (T1234 saw it): `rerun-if-changed=tests` watches the directory recursively, so editing a
  corpus file (`tests/corpus/*.toml`/`*.expected.json`) or any test reruns the build script and cargo
  rebuilds fe-vim's lib. Measure it.

Docs: TESTING.md's "Integration tests, one binary per crate" paragraph names fe-vim beside kiln-shell
(ids `<file>::<test>`, e.g. `cargo nextest run -p fe-vim -E 'test(=oracle::record_corpus_with_neovim)'`
for the recorder, the allocator test's own binary, nextest-only because of the time limit).

Before/after method. At the base: `cargo nextest list -p fe-vim --run-ignored all --message-format json`
and `... --profile ci --message-format json`; take every integration-test case (binary kind `test`) as
`<binary>::<test>` (529 at drafting, 4 ignored), and from the ci listing the cases filtered out by the
default-filter. On the candidate, the `it` binary's names (minus `it_lists_every_test_file`) plus
`pattern_build_memory::composing_leaves_stop_at_the_compiled_budget` must equal that set, and the ci
default-filter must leave out the same fe-vim tests. Sizes: sum the `binary-path` sizes of fe-vim's
test binaries from the same listing, and `du -sh` the target dir, before and after.

Out of scope: kiln/scripts/it_mods.rs (reused as is), ci.yml (T2192), fe-vim's src (doc comments that
name a recorder test bare still identify it), docs/decisions.

## Implementation notes

Measured on Linux (x86_64, debug `test` profile), each in a fresh target dir that built only
`cargo nextest list -p fe-vim --run-ignored all`:

| | base (4b75c87) | candidate |
|---|---|---|
| fe-vim test executables (lib + integration) | 172, 9,061,340,608 B (8.44 GiB) | 3, 166,678,952 B (0.16 GiB) |
| `du -sh` target dir | 9.0G | 730M |
| executables in `target/debug/deps` | 182 | 13 |
| `tests/corpus/motions.toml` touched, `cargo test -p fe-vim --no-run` | 0.59 s (nothing rebuilt) | 35.0 s, 40.0 s, 59.4 s (build script, fe-vim lib, `it`; shared host) |

A test file edit on the candidate is the same rebuild (35.1 s). Integration tests: 538 at the base
(4 ignored), the same 538 as `<file>::<test>` on the candidate (`it`'s 537 minus
`it_lists_every_test_file`, plus `pattern_build_memory::composing_leaves_stop_at_the_compiled_budget`).
The ci default-filter leaves out the same 14 cases (10 integration, 2 lib, the 4 ignored recorders
counted as not matching in both).

- Linux's `.config/nextest.toml` names the ten fe-vim integration tests once, in `[profile.ci]`'s
  default-filter; it has no fe-vim `[[profile.default.overrides]]` slow-timeout list (the Mac
  spec's second list), so only the one list changed.
- `cargo fmt --all --check` doesn't reach the test modules any more: rustfmt doesn't expand
  `include!`, so files listed in `$OUT_DIR/it_mods.rs` aren't formatted or checked (true of
  kiln-shell's since T1234 too; a misformatted line in `kiln-shell/tests/close.rs` passes
  `cargo fmt -p kiln-shell --check`). TESTING.md says to run rustfmt on them directly. Follow-up:
  the fmt stage (regatta.toml / ci.yml, out of scope here) could add
  `rustfmt --check --edition 2024 crates/fe-vim/tests/*.rs kiln/crates/kiln-shell/tests/*.rs`.
- Follow-up for the corpus cost: the generator watches `tests/` to see new files, cargo scans a
  watched directory recursively, so a `tests/corpus/` edit reruns it and cargo rebuilds the lib.
  Moving the corpus (and `tests/support/*.lua`) out of `tests/` would drop that; out of scope here.
