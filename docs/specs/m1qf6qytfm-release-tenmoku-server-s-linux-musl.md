---
task_uid: "01m9wb7jf067xd59m1qf6qytfm"
task: "T2506"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "release.yml's tenmoku-server job installs musl-tools on its two linux-musl rows (a case on the target inside the step, no if:, which scripts/test-release-workflow.sh refuses) and builds with CC_x86_64_unknown_linux_musl and CC_aarch64_unknown_linux_musl set to musl-gcc (cc-rs on aarch64 tries only aarch64-linux-musl-gcc)"
    required: true
    manual: false
  - id: "C2"
    text: "scripts/test-release-workflow.sh checks the musl-tools install and both CC variables in the tenmoku-server job"
    required: true
    manual: false
  - id: "C3"
    text: "ci.yml's linux job installs musl-tools and runs cargo check --locked -p tenmoku-server --bin tenmoku-server --target x86_64-unknown-linux-musl on every PR, after 'Free the workspace's test binaries'"
    required: true
    manual: false
  - id: "C4"
    text: "Manual: a workflow_dispatch run of release.yml on a ci/ branch passes tenmoku-server-linux-x86_64 and -linux-aarch64 (build, static check, smoke); the finish note gives the run URL and both archive sizes"
    required: true
    manual: false
  - id: "C5"
    text: "The finish note says the workflow edits need a human risk approval"
    required: true
    manual: false
---

# Release: tenmoku-server's linux musl builds get musl-gcc, since wasmtime, tree-sitter and its grammars now compile C through fe-lsp; and a PR-time musl check

## Implementation notes

- C4 done by the lead: workflow_dispatch of release.yml on ci/t2506-musl at a83f4fbfc, https://github.com/tenmoku-editor/tenmoku/actions/runs/49505813542 (a ci/ dispatch neither signs nor publishes). tenmoku-server-linux-x86_64 and tenmoku-server-linux-aarch64 both passed (build, static check, smoke). Packed archives: linux-x86_64 2519865 bytes, linux-aarch64 2307559 bytes.
- C5: these workflow edits (release.yml, ci.yml) need a human risk approval.
