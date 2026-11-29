---
task_uid: "01m8da1vxrwafgqzzzpmpqeapk"
task: "T2174"
rev: 1
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "fuzz/fuzz_targets/native_scanners.rs builds with cargo +nightly fuzz build native_scanners --fuzz-dir fuzz -s address, fuzzes only the stay-native set from the dependency's decision file (NATIVE_SCANNER fixes one grammar), and has no equality assert"
    required: true
    manual: false
  - id: "C2"
    text: "docs/decisions/khgdxezget-fuzzing.md has a Native scanners section: a 30-minute ASan run per stay-native grammar (host, options, executions, coverage, crashes); each new crash is minimized under fuzz/regressions/native_scanners/, with an upstream issue drafted in the finish note"
    required: true
    manual: false
  - id: "C3"
    text: "hostile_inputs_end_in_every_native_scanner (crates/fe-syntax/tests/native_scanner_inputs.rs) runs fixed-seed hostile variants for each stay-native grammar and replays fuzz/regressions/native_scanners/, under 10 s with the measured time stated; native_scanner_inputs_long is #[ignore]d and reads NATIVE_SCANNER_CASES"
    required: true
    manual: false
  - id: "C4"
    text: "fuzz/README.md lists native_scanners and how to run it"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-syntax passes; nothing under crates/fe-syntax/src or vendor/, and not fuzz/fuzz_targets/syntax_edits.rs, changes"
    required: true
    manual: false
---

# Fuzz the built-in grammars that stay native: a scanner-only cargo-fuzz target run per grammar under AddressSanitizer, and a bounded hostile-input test in the gate

# Fuzz the built-in grammars that stay native: a scanner-only cargo-fuzz target run per grammar under AddressSanitizer, and a bounded hostile-input test in the gate

User request (2026-11-26): the native grammars that the benchmark card's
decision keeps native (they can't move to WebAssembly) get fuzzed. Their C
external scanners run with the app's rights, so a memory bug in one, hit by
a hostile file, isn't sandboxed.

**Input:** the stay-native set in the decision file of the card this one
depends on. Fuzz exactly that set, and name it in the finish. If the set is
empty, block the card with that note.

## Today

- `fuzz/` (its own cargo workspace, run by hand on nightly; see
  `fuzz/README.md`) has `syntax_edits`. It takes arbitrary text in each
  language and incremental edits, and asserts the result matches a fresh parse. The record is
  `docs/decisions/khgdxezget-fuzzing.md` (T12): runs of about 10 minutes
  spread over every language, with known upstream mismatches (bash heredoc,
  markdown inline and others, in `fuzz/regressions/syntax_edits/`). Its
  equality assert keeps firing on those known mismatches, so time goes to
  them rather than to memory bugs. No grammar has had a dedicated run.
- Nothing in the gate feeds the native scanners hostile input.

## Do

1. **New target `fuzz/fuzz_targets/native_scanners.rs`**, with a `[[bin]]` in
   `fuzz/Cargo.toml`.
   - `NATIVE_SCANNER=<language>` fixes the grammar; unset, the first byte
     picks from the stay-native list.
   - the rest of the input is the text: a fresh parse, then up to 8 edits,
     each with an incremental reparse, then a full tree walk and highlight.
   - no equality assert, so the only failures are sanitizer reports,
     aborts, panics, hangs and out-of-memory. Run with
     `-timeout=10 -rss_limit_mb=2048`.
   - build fe-syntax with `no-query-budget`, as `syntax_edits` does.
2. **Seeds** in `fuzz/seeds/native_scanners/<language>/`, kept small and
   committed: the golden sample (`crates/fe-syntax/tests/golden/<language>.*`)
   plus a few hand-written hostile shapes for each grammar's scanner. For example:
   - unterminated and nested heredocs (bash)
   - deep indentation and block scalars (yaml)
   - nested fences and emphasis runs (markdown)
   - raw strings with many hashes (rust)
   - template literals and regex/division ambiguity (javascript, typescript)
   - f-strings and indentation (python)
   - CDATA and comments (xml)
   - raw text elements (html)

   Use only those that apply to the stay-native set.
3. **Runs:** each stay-native grammar alone, 30 minutes, under ASan with the
   C flags `fuzz/README.md` gives, `-len_control=0 -max_len=4096 -fork=4
   -ignore_crashes=1`. State the total hours and ask the lead before the
   build (about 600 MB with ASan) and before the runs. A Linux host with
   spare cores is fine, and saves holding the Mac; say which host ran it.
   - minimize each new crash into `fuzz/regressions/native_scanners/<language>-<hash>`.
   - per crash, draft the upstream issue text and a card proposal in the
     finish note, for the lead to file. Don't fix grammars here.
4. **Bounded gate test, new file `crates/fe-syntax/tests/native_scanner_inputs.rs`**,
   on stable without a sanitizer, so it catches aborts, panics and hangs. Its
   test is `hostile_inputs_end_in_every_native_scanner`.
   - for each stay-native grammar, a fixed-seed generator (`rand` is already
     a dev-dependency) makes mutated variants of the golden sample and the
     seeds: byte flips, splices, truncations, repeated delimiters, 10,000-deep
     nesting, a 1 MiB single line, NUL and lone surrogates, and edits with
     incremental reparses.
   - each parse must end, as a tree or as fe-syntax's bounded parse giving
     up, within the parse limit.
   - also replay every file in `fuzz/regressions/native_scanners/` as a
     crash-only check.
   - budget: the whole file under 10 s in the gate's test profile on the
     Mac. Measure it and state it.
   - an `#[ignore]`d `native_scanner_inputs_long` reads
     `NATIVE_SCANNER_CASES` (default 100,000), for a long stable run by hand.
5. **Docs:** a "Native scanners" section in
   `docs/decisions/khgdxezget-fuzzing.md`, with the runs table in the
   existing layout and the findings. Add a row for `native_scanners`, and
   how to run it, to `fuzz/README.md`.

## Scope and requirements

- Don't change any grammar, `vendor/` or fe-syntax source. Any crash goes to
  an upstream issue or a new card.
- `syntax_edits` and its regressions stay as they are.
- `fuzz/Cargo.lock` may change only for the new target's needs.
- Keep it lean: one target, one gate test file, one ignored long test.

## Implementation notes

- **Stay-native set fuzzed:** css, javascript, just, lua, rust, toml,
  typescript, tsx, from `docs/decisions/mmtvcy52fr-native-grammars-as-wasm.md`.
- **Input format:** plain bytes, so each seed is a text file as it stands. The
  text ends at the first `0xff` byte, and a hand-decodable edit script
  follows (two `u16` offsets, a length byte, then the inserted bytes). It
  doesn't use `arbitrary`, so the gate test can replay
  `fuzz/regressions/native_scanners/` without a new dev-dependency.
- **Reused:** `fe_buffer::Buffer`, `Syntax`, `ParseJob::run` and its caps
  for the bounded parse; `language_by_name`; `rand`'s `StdRng` (already a
  dev-dependency); the hang-guard pattern of `tests/runaway_parse.rs:26`
  (a helper thread with `recv_timeout`). The gate test reads the golden
  samples through the seed directories, which hold a copy of each, so it
  needs no second golden-sample loader (cf. `benches/tree_ratio.rs:30`,
  `tests/wasm_parity.rs:90`). No shared mutator or panic counter exists to
  reuse: `crates/fe-remote-proto/tests/frame_garbage.rs:70` inlines its own
  xorshift loop.
- **Copies, for a follow-up** (the shared home, a module in `fuzz/` both
  targets `#[path]` in, would mean editing `syntax_edits.rs`, which this card
  keeps as it is):
  - `highlights`: `fuzz/fuzz_targets/native_scanners.rs:154` copies
    `fuzz/fuzz_targets/syntax_edits.rs:88`, compiling only native injected
    languages; `crates/fe-syntax/tests/native_scanner_inputs.rs:317` copies
    that (and `crates/fe-syntax/tests/upstream_mismatches.rs:44` is
    another).
  - the tree walk: `native_scanner_inputs.rs:291` copies
    `native_scanners.rs:103`.
  - `decode`: `native_scanners.rs:173` copies `syntax_edits.rs:103`;
    `native_scanner_inputs.rs:592` is the same without the length cap.
  - `boundary`: `native_scanners.rs:187` copies `syntax_edits.rs:116`;
    `native_scanner_inputs.rs:600` copies it again.
  - the edit-script decoding (`native_scanners.rs:134`,
    `native_scanner_inputs.rs:494`) and the `NATIVE` list
    (`native_scanners.rs:36`, `native_scanner_inputs.rs:68`): the fuzz
    crate and fe-syntax's tests can't share a module in scope. The test
    checks the list against `fuzz/seeds/native_scanners/`'s directories.
- **`fuzz/Cargo.lock`:** any fuzz build now rewrites it. It was stale since
  the 0.3.1-preview.1 bump and fe-buffer's `fe-host` dependency, which brings
  dunce, tempfile and fastrand, at the root lock's versions. Nothing else
  changed.
- **ASan link on macOS:** with Xcode's clang 21 no target using fe-buffer
  links under `-s address` ("initializer pointer has no target": ASan's red
  zones around `inventory`'s `__mod_init_func` constructors in fe-text,
  fe-buffer and fe-syntax). `RUSTFLAGS="-Cllvm-args=-asan-globals=0"` fixes
  it, and the C code keeps its global instrumentation through `CFLAGS`.
  Recorded in `fuzz/README.md`.
- **Gate shapes:** each grammar's 1 MiB line is one scanner token (template
  text, raw string or block comment body, long string, whitespace run,
  recipe line, JSX text). A line cycling through all the delimiters gave
  up at the 5 s cap in a debug build (grammar C is built at opt-level 0
  there) for most grammars, which costs the gate time without testing
  anything new. just's nesting is 10,000 parentheses in one interpolation:
  repeating `{{(` is quadratic (finding 6 in the decision file) and gives
  up at the cap.
- **Runs:** 8 × 30 minutes with `-fork=4`, one at a time on the Mac: 4.0 h
  of wall time, 16 worker-hours. No memory errors, aborts, panics or
  out-of-memory. 8 timeouts in typescript and tsx, all one tree-sitter
  error-recovery loop that 0.27.2 fixes (finding 7, the same cause as
  finding 3). Four minimized texts are in
  `fuzz/regressions/native_scanners/`. Round 2 redid six of them, see
  below.
- **Minimizing:** `cargo fuzz tmin` can't shrink these, because no single
  parse passes `-timeout`: each runs to fe-syntax's cap, and nine of them
  add up. I minimized them with throwaway tools in my scratchpad instead, so
  nothing new is in the repo: a release-build replay that stops each parse
  at a chosen cap, a delta-debugging script, and a probe crate on stock
  crates.io tree-sitter 0.27.0 and 0.27.2. The decision file describes the
  method.
- **Regressions alongside the cases:** the gate test replays each
  regression on a thread of its own while the grammars' cases run, because
  each one runs to the 5 s cap until tree-sitter takes the fix. The test
  takes 5.14 s now, and took 1.46–1.51 s without them. It goes back to
  about that once the fix is in.
- **Review round 1 (codex, gcej9d):**
  - F1: `within` (`native_scanner_inputs.rs:249`) runs every job, a
    grammar's cases or a replay, on an unjoined thread and returns the
    names still running at the 60 s limit, so a scanner stuck in C fails
    the test there. It extends the `recv_timeout` pattern of
    `tests/runaway_parse.rs:26` from one parse to a set of jobs.
    `a_stuck_job_fails_at_the_limit` drives it with a job parked for good.
  - F2: the target's highlight compiled every injected language, so six
    round 1 runs also ran grammars outside the set (rustdoc's Markdown, bash,
    python, c, regex, and anything JavaScript's injections name). It now
    compiles only the eight and asserts after each input that nothing else
    is loaded; the gate test asserts the same. I redid those six runs
    (round 2 in the decision file); css and toml have no injections query.
  - F3: regressions replay with the target's tree walk and highlight.
  - Round 2's tsx run found two more texts for finding 7's loop, now
    `tsx-1064e225…` and `tsx-c5acc2c0…`.
