---
task_uid: "01m8t6a2z6bxaf8csbd71kdda9"
task: "T503"
rev: 2
type: "feature"
complexity: "l"
criteria:
  - id: "C1"
    text: "Process control runs on channel 5 and each child gets its own dynamic channel (`Open` on channel 0); stdin, stdout and stderr are raw Data, and exit status and kill (TERM then KILL to the process group) work (crates/tenmoku-server/tests/process_service.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "`which` and `login_path` answer from the host, with the login-shell PATH found the way fe-lsp's LoginPath does"
    required: true
    manual: false
  - id: "C3"
    text: "crates/fe-remote-client/tests/remote_process.rs: RemoteHost's ProcessHost runs a program on an in-process server and a flooding child does not delay an echo on another channel beyond one chunk"
    required: true
    manual: false
  - id: "C4"
    text: "Processes belong to the session and end with it at teardown"
    required: true
    manual: false
---

# Remote processes: tenmoku-server's process service and RemoteHost's ProcessHost, so runs, tests, test lenses, formatters and notebook kernels run on the host (remote 6a) (Mac T2062)

# Remote processes (remote 6a)

D § 2.2 (process control channel 5, dynamic channels, opaque payloads), § 2.4 (per-channel credits), § 3 (sessions own processes; the server links fe-lsp's spawning half for LoginPath), § 5 (ProcessHost), § 13 phase 6 (runs, tests, formatters).
The language server and debug adapter launchers are cards 6b/6c. Resumable run output across a drop is T1991.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

**Wire (fe-remote-proto `process.rs`).** `OpenTarget::Process(ProcOpen)` on channel 0 answers the
usual `Opened{chan}` then `End(Ok)`. The program's channel opens with one postcard body,
`ProcStarted{id, pid, stderr}`, and everything after it is raw `Data`: stdout host→client (ended
`Ok` at its EOF), stdin client→host (the client's `End(Ok)` is the program's EOF; its cancel of the
host's direction closes stdout there, as dropping a local reader does). A stderr piped apart gets a
second dynamic channel, named in `ProcStarted.stderr`; `ErrPipe::Stdout` shares stdout's. Channel 5
carries `ProcessOp` (`Which`, `LoginPath`, `Exited`, `Signal`, `Wait`, `Kill`, `Cancel{grace_ms}`,
`Release`) answered in `ProcessData`; `frame::check_body` now types requests and data on channel 5.
Control ops name a program by `ProcId`, a per-session serial that is never reused, not by pid: a
signal sent after the reap reaches nothing rather than a later program given the same pid.

**Server (tenmoku-server `process/`).** Programs start through `Hosts.process` (new field; default
fe-host `LocalProcess` with `HostShell::system()`), so each is a kiln-core `ProcessTree` group. A
per-session `Table` holds them (`Session.processes`), across links: a lost link leaves them running,
their pipes parked open, and a resumed session reaches them (tested). Teardown TERMs every program's
group with the session's groups, KILLs at `TERM_WAIT`, then releases and reaps them; their exits are
in `TornDown.exits` (every program reaped once the session began to end, whatever reaped it: a
teardown's KILL can end one mid-cancel before it's released) and their pids in `SessionInfo.groups`. The host's spawn runs outside the
table's lock (the table counts starts under way), so a launch that stalls holds up neither the
session's process control nor a teardown. Releasing the session's programs (`Table::release`)
waits for nothing: their keepers kill and reap them, one that starts once they're let go is let
go as it starts, and the teardown's account comes once the last, those starting included, is
reaped. So when the session-reaper thread can't start, the programs are still released and
reaped, and the teardown is recorded once they are; only the shell groups' leaders stay zombies, as
before (review F5; `testing::fail_reaper_thread_of` fails one session's reaper, so the test runs
beside others tearing sessions down). Two threads per
program: a watcher waits for the exit with `waitid(WNOWAIT)` (so `Exited` answers without reaping,
and what the program left running may still run, as local `try_wait`), and a keeper owns its
`ProcessExit`, its only reaper, and acts on an order as it comes: kill/release at once
(`ProcessExit::kill`, which kills the leader itself as well as its group, so a leader that left its
group is still reached), a cancel at once (`cancel_within`: TERM once, KILL at the deadline), a
wait once the watcher has seen the exit. An order that comes while the keeper is busy hurries it
through `ProcessKill` (a kill, a release or a teardown KILLs the group and the leader itself; a
nearer cancel deadline does so then), so the keeper's `cancel_within` ends at once even for a leader
that left its group: kiln-core's `TreeHandle::kill` now sends SIGKILL to the program as well as its
group, under the lock that keeps it unreaped, as `ProcessTree::kill` already did (review F1; local
runs had the same gap). A cancel's grace is still capped at a minute.
`pipes.rs` splices pipes to a channel with two threads taking turns at the stream under a lock, as
fe-remote-proto's relay does. Output is read only once its pipe is readable: the thread waits on a
`Poller` over the pipe's fd (fe-host's new `ProcessIo::stdout_fd`/`stderr_fd`), which a watcher of
the stream's `StopSignal` notifies, as the pty's loop is woken (`pty::WATCH_STACK` reused). So the
client's cancel of an idle stdout or stderr closes the pipe at once, and the program's next write
fails; a lost link parks it open instead (review F4). A host that gives no fd is read as it comes,
and the stop is seen at the next write.

**Client (fe-remote-client `remote/process.rs`).** `RemoteHost::spawn` runs the open with
`Retry::Never` and keeps the `Attempt` it ran on: exit, signals and reaps go to that connection
only, failing with `LinkError::Lost` once it is gone (no session resume until T1991). stdin/stdout
handles poll the shared stream in the caller's thread (no thread per pipe). `try_wait` reads the
`Exited` answer the host pushes, without a round trip. Dropping the exit queues the release, and a
signal is queued on the link in the caller's thread (so signals go in
order) with `Mux::notify`, a request whose answer nobody waits for: the mux credits it back and lets
it go as it comes, and unlike a dropped request's stream it isn't taken back before it's sent (D § 11:
an interrupt, a quit or a drop on the UI thread awaits no network, and neither a signal nor a
release spends a thread, so there is no thread whose start can fail; review F2 for signals, F6 for
the release). A signal is true unless the program is known to be
reaped here or the link is gone; the host signals nothing once it has reaped it.
`login_path` is cached per `RemoteHost` once answered.

**Mux writer (fe-remote-proto `mux`).** The writer flushes the small frames it holds before it takes
a frame that wouldn't fit beside them (`Outq::next_len`), so another channel's frame queued
meanwhile still has its turn first: a flood puts at most one chunk of payload ahead of an echo,
never held small frames and then a chunk (measured: one 65536-byte chunk; tested both ways).

**Reused / extended.** fe-host `LocalProcess`, `ProcSpec`, `ProcessIo` (extended: `stdout_fd`,
`stderr_fd`); kiln-core `ProcessTree` (through `LocalProcess`; `TreeHandle::kill` extended to reach
the program itself); fe-lsp `LoginPath` (`HostShell` wraps it); server `forward::Channels::claim`,
`services::{on_a_thread, absolute, io_failure}` (`on_a_thread` made `pub(crate)`); fe-remote-proto
relay's `Wakeup` (made `pub`, re-exported) for the server's pumps; the mux's `WRITE_BUFFER` (made
`pub`); client `fs::{request, ended, mux_failed}`, `Wakeup`,
`Conn::run_on`/`Attempt`, `wire`; tests reuse `tests/common` (both crates) and
`fe_remote_proto::testing::watchdog`. fe-remote-proto's mux gained `Mux::notify` (a request whose
answer nobody waits for) for the client's signals; the pty's stop-watch pattern
(`StopSignal` + `Poller::notify`) for idle output.

**Follow-ups to file (outside this scope).**
- fe-lsp as a server dependency pulls wasmtime/cranelift and the tree-sitter grammars (through
  fe-nav/fe-syntax) into the static musl server: its normal dependency tree goes from ~230 to ~800
  packages. D § 3 asks only for the spawning half. Moving `LoginPath`
  (crates/fe-lsp/src/launcher.rs:645) into fe-host, which already has the `LoginShell` trait, would
  let the server drop fe-lsp, and would give the two `LoginShell` impls over `LoginPath` one home:
  fe-workbench's `SystemLoginShell` (crates/fe-workbench/src/run_process.rs:891) and the server's
  `HostShell` (crates/tenmoku-server/src/services/mod.rs:65). The musl release build with the new
  dependencies is not exercised by the gate.
- The keeper's non-reaping wait (crates/tenmoku-server/src/process/table.rs, `exited`) repeats
  kiln-core's private `Group::wait_exited`/`wait_for` (kiln/crates/kiln-core/src/platform/process_tree.rs:614-668).
  A public non-reaping blocking wait on `ProcessTree` (and `ProcessExit`) would replace it.
- remote_process.rs's `served_on` starts an in-process session over its own link because
  `common::Served::with`'s `shape` can't take the OS socket buffer out from between the host's
  writer and the test (crates/fe-remote-client/tests/common/mod.rs:258); its `Login` stub mirrors
  fe-host's (crates/fe-host/src/process_tests.rs:165).

**Carried finding T515 F1** (fs.rs:655): not addressed; this card doesn't touch
crates/fe-remote-client/src/remote/fs.rs (it only calls its `request`/`ended`/`mux_failed`).

**Testing note.** Under plain `cargo test` (all of a test binary in one process),
`daemon_attach::the_daemon_exits_its_linger_after_its_last_session` fails intermittently with the
lock still held after the daemon exits: another test's fork holds the lock file's descriptor until
its exec. It passes every time with `--test-threads=1` and under nextest, as the gate runs it.
The same window is why the idle-cancel tests have the program write in a loop after the cancel
rather than once. remote_process.rs's flood tests count the server's reads through a wrapping host
that withholds the stdout fd, so the server reads as output comes and each read it begins is told;
what they measure is the mux writer's order, which doesn't depend on that wait.
