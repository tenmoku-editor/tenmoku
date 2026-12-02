---
task_uid: "01m7x6f9qjdvggq9fjwnrk4r0p"
task: "T2064"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "The server puts a `tenmoku` shim first on remote terminals' PATH; running it sends a server-originated request (high id bit) carrying the absolute host paths and line:column suffixes (crates/tenmoku-server/tests/open_shim.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "The client opens each in the window that owns the session (crates/fe-workbench/src/tests/remote_open_shim.rs); `--wait` returns when those tabs close"
    required: true
    manual: false
---

# The remote tenmoku shim: `tenmoku file.rs` in a remote terminal opens the file in the owning window over the protocol (remote 7b)

# Remote tenmoku shim (remote 7b)

D § 6 (IPC handoff row: "A tenmoku shim the server puts on remote terminals' PATH sends opens over the protocol to the owning window (phase 7)"), § 2.2 (server-originated requests). Design § 1 ("From a remote terminal").

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

Choices are in `docs/decisions/fjwnrk4r0p-remote-open-shim.md`.

Reused or extended: fe-remote-proto's frames, `Mux::request` and `StopSignal`
(gained `at_end`, for T2063 F5); tenmoku-server's `Paths::secure`, its folder
check factored out as `paths::private_dir`, and `pty.rs`'s `Notify`;
fe-workbench's `open_document_at`, `folder_window_above`, `open_remote` and
`PendingHost`; `tests::remote_window`'s `app`/`window_on`/`connect` and
`terminal_tabs_tests`' `until`.

T2063 F5 is fixed (`crates/tenmoku-server/src/pty.rs`, regression in
`pty_tests.rs`).

Review F4: the copies below can't be shared within this card's scope. The lead
files follow-ups (AGENTS.md, "Reuse before you write"), so there's no card
number yet; proposed: "Share the command line's positions and `--wait`'s
tracking between fastedit, tenmoku-server and fe-workbench, and the remote
tests' session and pty clients", with scope `crates/fe-host/src/**`,
`crates/fe-workbench/src/**`, `crates/fastedit/src/{cli,wait,ipc}.rs` and
`crates/tenmoku-server/{src,tests}/**`.

Copies whose shared home is out of this card's scope, for a follow-up:

- `crates/tenmoku-server/src/shim.rs` `file`/`number_suffix`/`absolute` and
  `crates/fastedit/src/cli.rs:260`, `:288`, `:303`: the command line's
  positions. Shared home: fe-host.
- `crates/fe-workbench/src/remote_window.rs` `mod opens`' waits and
  `crates/fastedit/src/wait.rs`; its `while_open` and
  `crates/fastedit/src/ipc.rs:1075`. Shared home: fe-workbench.
- `crates/tenmoku-server/src/shim.rs`' private socket and script and
  `crates/fe-git/src/askpass.rs:377` (a dependency tenmoku-server hasn't).
- `session` in `crates/fe-workbench/src/tests/remote_open_shim.rs` and the
  private one at `tests/remote_window.rs:177`.
- `KillDaemon` in `crates/tenmoku-server/tests/open_shim.rs`,
  `pty_service.rs:377` and `daemon_attach.rs:22`, and the pty client in
  `open_shim.rs`, `src/pty_tests.rs` and `pty_service.rs`: for `tests/common`.
- T2063 F4's others are untouched: `pty.rs` `start` and fe-terminal's
  `session.rs`, and `served` in fe-remote-client's tests.
