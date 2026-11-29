---
task_uid: "01m8j7jtvpr74mp1h62ztmgdk0"
task: "T2221"
rev: 1
type: "docs"
complexity: "xs"
criteria:
  - id: "C1"
    text: "docs/lead.md says lanes_max = 2, drops the ask-before-build/finish rule, and states the combined-stack and ci/* push rules"
    required: true
    manual: false
---

# docs/lead.md: workers build and finish without asking, two Mac lanes, combined host stacks, lead pushes ci/* evidence branches

docs/lead.md's "What differs here" is stale and has been slowing landings (user decision 2026-11-28):

- It says the Mac runs one lane (`lanes_max = 1`). regatta.toml has had `lanes_max = 2` since 2026-11-01.
- It tells the lead to make each worker ask before any cargo build and before `rgt finish`, one go at a time.
  Replace with: workers build and run `rgt finish` without asking. Regatta runs one gate stage at a time
  (`pipeline.max_parallel = 1`) and scripts/ci-env.sh refuses a build cleanly under FASTEDIT_MIN_FREE_GIB
  (exit 75): on that refusal the worker waits and retries. Workers still ask before pushing to origin.
- Host batches: land every READY batch from all hosts together in one stack gate rather than one gate per
  batch, and ask host leads to batch each finished lent card at once.
- The lead may push `ci/*` branches and open draft CI-only PRs for evidence runs without asking; never main.
