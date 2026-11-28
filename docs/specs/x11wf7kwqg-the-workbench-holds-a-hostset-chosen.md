---
task_uid: "01m877m7f506yhyvx11wf7kwqg"
task: "T442"
rev: 2
type: "refactor"
complexity: "l"
criteria:
  - id: "C1"
    text: "A Workbench holds its ProjectLocation and a HostSet (LocalHost for a local location; fs, watch and search), and every site listed in scope reads, writes, lists, watches and searches through it instead of std::fs or fe-project free functions. Known limit: opening a file into a tab and saving (manual and auto save through SaveJob) still use the local path; they move in the follow-up card (items 6-8 of docs/decisions/x11wf7kwqg-workbench-host-set-scope.md)"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-workbench/src/tests/host_set.rs: a workbench given a recording FsHost/WatchHost/SearchHost wrapper over LocalHost sees tree create/rename/trash/undo, Quick Open, Find in Files and project replace go through the wrapper"
    required: true
    manual: false
  - id: "C3"
    text: "A Conflict{current} from the host drives the existing changed-on-disk flows that go through the host in scope (DiskSync reload or keep, auto save skip) unchanged; the existing workbench tests pass"
    required: true
    manual: false
---

# The workbench holds a HostSet chosen from its ProjectLocation, and its file sites (loader, disk sync, auto save, project replace, encoding picker, project tree and tree undo, watcher and search callers) go through it, no behaviour change (remote 1a, workbench)

# Workbench file sites through the HostSet (remote 1a, workbench)

D § 5 ("A window holds a HostSet ... chosen from its ProjectLocation"), the FsHost/WatchHost/SearchHost rows' site lists, § 7 ("Stamp conflicts": the existing flows are shared by local and remote), § 10 (a project's settings file is read through FsHost and watched through WatchHost: include it if it lives in a scoped file, else note it).
Agent and chat tools (`agent_tools.rs`, `chat_tool_loop.rs`) stay on std::fs: they are local only (D § 10) and get hidden in remote windows by card 5d. lsp.rs's watched-files use is left for card 6b (lsp.rs is busy with T1739/T1741). Several ready cards touch fe-workbench/src/lib.rs: rebase.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

Choices, the site table (what goes through the host and what stays local,
and why), the project replace's beneath calls and the tests are in
`docs/decisions/x11wf7kwqg-workbench-host-set.md`.
