---
task_uid: "01m8vfxg6k4bnx27cr53rj75td"
task: "T2328"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "regatta.toml [timeouts] stage is \"45m\", with a comment giving the user approval date and reason"
    required: true
    manual: false
  - id: "C2"
    text: "docs/lead.md states the Mac runs two lanes, and has the filing rules (scope from landed precedent, no l/xl readied, base-compiling test switches) and the no-stack-gate-during-finish rule"
    required: true
    manual: false
  - id: "C3"
    text: "rgt config check passes"
    required: true
    manual: false
---

# Lead rules from the 12-02 token review: test stage timeout 45m, card scope from landed precedent, no l/xl cards readied, no stack gate during a finish

User-approved 2026-12-02 after a token-use review: in 24 h the Mac spent ~564M tokens for 4 landed Mac tasks. Most of the spend was rework: T2055 took 14 finish runs and 6 respecs, T1710 19 finish runs and 2 respecs. Causes: cards filed without the files the change has to touch, large cards, and test stages timing out at 30 min under load. This card writes down the fixes.

## regatta.toml

`[timeouts] stage = "30m"` becomes `"45m"`. Add a comment: user-approved 2026-12-02; T2055 and T2302 finish runs timed out at 30 min under load while their runs on a quiet Mac took ~25 min.

## docs/lead.md (fastedit's lead notes)

1. Fix the lane count: the Mac runs **two** lanes (`lanes_max = 2` since 2026-11-01), not one.
2. New section **Filing cards**:
   - Scope comes from the closest landed precedent, not from the design doc's file list. Read the precedent's landing commit (`git show --stat <sha>`) and copy the files it really touched: interface files (`.wit`), host runners (`plugin_host.rs`), and the merge and dispatch sites the change flows through. T1710 and T1711 each blocked on day one because the design's A1/A2 rows missed these.
   - Size: no card is readied at `l` or `xl`. Split it into `s`/`m` cards, each landable on its own and joined by `--depends-on`, before readying. A ready card found at `l` goes back to the inbox (`rgt task inbox`) until it is split.
   - A bugfix whose fix breaks existing tests under `**/tests/**` must keep those tests compiling against the base API: the regression stage overlays every `tests/**` file onto the base. Put test-only switches in a test-support file (e.g. `src/tests/mod.rs`) and read them from the fix under `#[cfg(test)]` (T2302 r4).
3. In **Host batches**, add: never run a stack gate on the Mac while a Mac lane's `rgt finish` is running. Wait for the finishes to end or go idle. Concurrent gates pushed finishes past the stage timeout (T2055, T2302).
