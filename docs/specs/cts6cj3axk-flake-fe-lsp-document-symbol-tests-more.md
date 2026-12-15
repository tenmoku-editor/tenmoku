---
task_uid: "01m9wjj1qbd6ta8vcts6cj3axk"
task: "T2508"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "Under gate load (load average ~38, stack 315 on 12-15) the test's 10 s real-time answer() deadline at crates/fe-lsp/src/document_symbol_tests.rs:33 expired; alone it passes in 2.5 s. The test no longer fails because a loaded machine is slow: a deadline load can't reach (e.g. 60 s, as other fe-lsp tests use) or no deadline, keeping a clear message when the server truly never answers."
    required: true
    manual: false
  - id: "C2"
    text: "Proof: the test passes 20 times under load; the finish note gives the command and counts."
    required: true
    manual: false
---

# Flake: fe-lsp document_symbol::tests::more_than_the_cap_are_truncated panics 'no answer in 10 s' under load
