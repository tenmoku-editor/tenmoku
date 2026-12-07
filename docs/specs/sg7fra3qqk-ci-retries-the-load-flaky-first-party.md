---
task_uid: "01m972jghg856gsjsg7fra3qqk"
task: "T847"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "cargo nextest list --profile ci -E with the new override's filter lists exactly the fe-workbench first_party_paths and first_party_todos tests and the fe-terminal shell_integration marks_survive_* tests."
    required: true
    manual: false
  - id: "C2"
    text: "The override sets retries = 2 under [profile.ci] only, with a comment naming the tests and saying to remove each when its flake is fixed; [profile.default] is unchanged."
    required: true
    manual: false
---

# CI retries the load-flaky first_party_paths, first_party_todos and fe-terminal marks_survive_* tests (nextest ci profile, interim) (Mac T2381)

## Why

Under load on GitHub's runners, three groups of tests time out now and then, and one such failure
turns main red although the change is fine:

- fe-workbench `first_party_paths` and `first_party_todos` (the first-party plugin tests; real-time
  plugin calls starve under load, pass alone in under 10 s);
- fe-terminal `shell_integration` `marks_survive_*`.

Add them to CI's retry list, the way the six FSEvents tests already are (.config/nextest.toml,
`[[profile.ci.overrides]]` with `retries = 2`). This is interim: the comment says to remove each one
when its flake is fixed. A pass after a retry is still reported FLAKY in the JUnit report.

Change only `[profile.ci]`; the default profile (lanes and the gate) keeps no retries, so a lane
still sees the flake.
