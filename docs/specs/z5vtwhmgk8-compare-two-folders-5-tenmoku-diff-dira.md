---
task_uid: "01ma2bsk0m54kvxrz5vtwhmgk8"
task: "T552"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "cli::diff_folders_tests::two_folders_parse_to_a_folder_diff passes, and cli::diff_tests passes unchanged (a folder and a file is still DiffError::Folder with today's message)"
    required: true
    manual: false
  - id: "C2"
    text: "ipc::diff_folders_tests::a_running_instance_opens_the_folder_compare passes: --diff l r handed over IPC opens the folder compare in the window a launch would use, not a new window rooted at r, and the reply says diff; with --wait it ends once that tab closes"
    required: true
    manual: false
---

# Compare two folders 5: tenmoku --diff <dirA> <dirB> opens the folder compare, at launch and over IPC to a running instance, with --wait; a folder and a file stays an error (Mac T2535)

# Compare two folders 5: tenmoku --diff <dirA> <dirB> opens the folder compare, at launch and over IPC

Part 5 of 5 split from T2322 (full design: `rgt task show T2322`). Builds on part 2, where
`Workbench::open_compare` with two folders opens the folder compare and `has_compare` sees it.

## Change

- `crates/fastedit/src/cli.rs`: `diff_files` accepts two existing local folders. A folder and a file stays an
  error with today's `DiffError::Folder` message, so `cli_diff_tests.rs` passes unchanged. `Cli::plan` for
  two folders: the root as a launch on the right folder's parent would have it, nothing opened.
- Launch: `main.rs` already calls `open_compare`, which handles folders after part 2; `main.rs` is not in
  scope. If it turns out to need a change, block and ask.
- IPC: `ipc.rs` `route_diff` picks the window for a folder pair as a launch would (the window whose root holds
  the right folder, else a new window on its parent), not a new window rooted at the compared folder itself.
  `--wait` ends when the folder compare tab closes (through `has_compare`).
- `docs/user/src/getting-started.md`: the `--diff` paragraph mentions two folders.

## Tests

New files, each declared from its module as the existing ones are: `crates/fastedit/src/cli_diff_folders_tests.rs`
(from `cli.rs` as `mod diff_folders_tests`) and `crates/fastedit/src/ipc_diff_folders_tests.rs` (from `ipc.rs` as
`mod diff_folders_tests`), reusing the helpers in
`cli_diff_tests.rs` and `ipc_diff_tests.rs` (make them `pub(super)`) rather than copies.

## Implementation notes

- Reused `route_document` (fe-workbench) for the folder pair by routing a probe path inside the right folder, so the window whose root holds it wins and otherwise a new window opens on its parent; split `document_window`'s window listing into `local_windows`, shared by both.
- Tests reuse `cli_diff_tests::folder` and `ipc_diff_tests::request` (now `pub(super)`).
- `--wait` for folders rides on the existing `has_compare` watch in wait.rs (`add_compare`); the IPC test checks that the folder compare stops being seen once its tab closes, but not wait::serve itself: `crate::wait` isn't in the integration-test binaries that pull in ipc.rs by path.
- Review round 2 F3: `folder_window` (crates/fastedit/src/ipc.rs, deepest-containing-root) repeats the root selection in `route_document` (crates/fe-workbench/src/open.rs:319). Sharing it needs a folder-containment mode there, outside this scope.
- Review round 2 F2: a `wait::serve` test with a socket-backed Handoff belongs in crates/fastedit/src/wait_tests.rs or tests/wait_close.rs, both outside this scope (`crate::wait` is absent from the other integration binaries that include ipc.rs by path, so it cannot sit in ipc_diff_folders_tests.rs).
