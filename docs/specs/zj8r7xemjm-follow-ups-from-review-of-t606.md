---
task_uid: "01m8efzsrsrvqcazzj8r7xemjm"
task: "T760"
rev: 2
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T606

Findings of the review of T606 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-runlog/src/libtest.rs:207: Removing the artifact hash makes distinct binaries share an identity. Two workspace packages with tests/common.rs produce different common-<hash> artifacts but both become binary "common"; identically named tests then have identical TestIds, so their results overwrite or merge.
  fix: Preserve enough artifact or package identity to distinguish binaries, update the documented identity convention, and add a fixture containing two binaries with the same artifact stem and test name.
  instances: crates/fe-runlog/src/libtest.rs:207

- F2 medium crates/fe-runlog/src/libtest.rs:230: A captured output line is treated as a block terminator solely because its text resembles runner output. For example, a failing test that prints "failures:" before its assertion has its block closed at that printed line, and its remaining output and assertion are discarded. The other header/status checks have the same premature-termination behavior.
  fix: Validate runner framing and expected block/list context before ending a captured block, buffering ambiguous lines when necessary. Add regressions for captured output containing summary, block-header, and cargo-status text.
  instances: crates/fe-runlog/src/libtest.rs:230

- F3 medium crates/fe-runlog/src/libtest.rs:163: The uncaptured-output path remembers only the test name and drops every intervening output line. With --nocapture --test-threads=1, a failed assertion therefore produces Started followed by Failed { output: "" }, even though its panic and assertion were present in the input; no captured stdout block follows to recover them.
  fix: Buffer output for the awaiting test and attach it when its failure completes, preserving the output already present after "test name ... ". Add an uncaptured failed-assertion test.
  instances: crates/fe-runlog/src/libtest.rs:163

- F4 medium crates/fe-runlog/src/assertion.rs:161: The current assertion's right value is bounded only by a backtrace marker or EOF. When an assertion panic is followed by another panic and the first has no backtrace note, the returned right value includes the next thread/panic header and its message. This occurs naturally after an earlier panic has consumed Rust's once-per-process backtrace note.
  fix: Bound parsing to the selected panic record, including detecting subsequent panic headers, before extracting its values. Test multiple panics in one failed test output without a backtrace marker between them.
  instances: crates/fe-runlog/src/assertion.rs:161

- F5 medium crates/fe-runlog/src/assertion.rs:100: The first "\n  left: " inside an optional assertion message is mistaken for the value separator. A valid message such as "diagnostic\n  left: annotation" makes message become "diagnostic" and left become "annotation\n  left: 1" instead of "1".
  fix: Disambiguate message content from the actual value section and add a multiline-message regression containing a left-label line.
  instances: crates/fe-runlog/src/assertion.rs:100

- F6 medium crates/fe-runlog/src/assertion.rs:125: The legacy parser interprets the first backtick-colon-space inside the right value as the optional-message separator. An ordinary string value such as "a`: b" is printed by Debug with that substring intact, so the parser truncates right and invents a message even when the assertion had none.
  fix: Recognize the outer legacy value delimiter while respecting quoted Debug strings, and test backtick-colon-space inside right values both with and without an assertion message.
  instances: crates/fe-runlog/src/assertion.rs:125

## Implementation notes

- Scope added by respec: `crates/fe-workbench/src/test_runner.rs` (F1). Its
  test sink found a result's executable by cargo's name without the hash.
- F1: `TestId.binary` under `cargo test` is now the artifact's file name with
  cargo's hash (`common-1111111111111111`); the convention is documented on
  `TestId`. The sink takes the executable from the event, so its second
  parse of `Running` lines (`running_executable`, the `running` map) is gone.
  It still renames a result to nextest's binary id when cargo described the
  artifact, and otherwise to the unhashed name, so history and reruns behave
  as before. `docs/decisions/wsdj4vx3ae-test-run-detail.md` still says
  `TestId.binary` has no hash: true of the workbench's ids, no longer of the
  parser's.
- F2: a block ends at the next block of a same-result test that hasn't had
  one, or at a closing list that has a blank line before and after, names
  every such test and is followed by the next list or `test result:`. The
  rules are in `libtest.rs`'s module docs.
- F3: also reads a result that `print!` output left on the same line
  (`partFAILED`), checked against real `--nocapture --test-threads=1` output.
  `- compile` (a `no_run` doc test's mode) is now stripped from result lines,
  as the other modes are, so its block matches.
- F4–F6: `panic_end` also stops at the next `thread '…' panicked at` line; a
  current assertion with a message is split at the last labels; a legacy
  right value is scanned past quoted `Debug` strings and `char`s.
- Reused: `panic_end`, `line_starts`, `cargo_status`, and the sink's
  `unhashed`.
- For a follow-up: two places recognise a panic's header line,
  `is_panic_header` (`crates/fe-runlog/src/assertion.rs:226`, a boundary) and
  `rust_panic` (`crates/fe-workbench/src/task_problems.rs:371`, which also
  reads the location). The shared parse belongs in `fe-runlog`;
  `task_problems.rs` is outside this task's scope.

Known limits, where the text alone can't tell the runner's lines from a
test's:

- Captured output that is exactly the block header of another same-result test
  without its block yet, or a whole closing list naming every one followed by
  a line libtest could write there, still ends the block.
- A block cut off before its closing list now runs to the end of the output,
  rather than to the next `Running` line.
- Uncaptured: a result printed straight after `test name ... ` is taken at
  once; a printed test-binary `Running` or `Doc-tests` line ends the binary.
- A message that quotes a `right:` label and then a panic header is cut at
  that header; a hand-written `Debug` that writes the labels can move the
  split.
