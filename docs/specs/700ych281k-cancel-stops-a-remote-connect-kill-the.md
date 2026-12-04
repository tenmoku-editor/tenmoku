---
task_uid: "01m90yw3agkgvjkp700ych281k"
task: "T457"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Connector::connect takes a cancel token (a cloneable handle); cancelling it while ssh runs kills and reaps the spawned link's child, and connect returns promptly with a Cancelled error (crates/fe-remote-client/tests/connect_cancel.rs, over the fixture transport, checks the child is gone)"
    required: true
    manual: false
  - id: "C2"
    text: "Cancelling while a sign-in prompt waits withdraws the prompt (Withdrawn), and the window's askpass dialog closes"
    required: true
    manual: false
  - id: "C3"
    text: "Cancelling while the release archive downloads stops the download (the fetch future is dropped, nothing cached for that build) and while it uploads stops the upload loop; both tested"
    required: true
    manual: false
  - id: "C4"
    text: "Dial carries the token: the pill's Cancel (PillAction::Cancel) cancels the dial in progress instead of only bumping RemoteLink.attempt, and the pill reads Disconnected (src/tests/remote_connect_cancel.rs with a test dialer that waits on the token)"
    required: true
    manual: false
  - id: "C5"
    text: "A cancelled connect's log keeps what was logged up to the cancel, then 'cancelled'"
    required: true
    manual: false
---

# Cancel stops a remote connect: kill the ssh child, withdraw its sign-in prompt, stop the server download and upload (T2055 review F3; T1991 part 2) (Mac T2330)

# Cancel stops a remote connect: kill the ssh child, withdraw its sign-in prompt, stop the server download and upload (T2055 review F3; T1991 part 2)

Split from T1991 (rev 4), part 2. Carried finding **F3 (high)** of T2055's review (codex r1, 8jdm2k), from `docs/decisions/003jbfnfs2-review-r1-scope.md`:

> Cancel doesn't stop ssh, prompts or the install. Files needed: `crates/fe-remote-client/src/connect.rs` (`Connector::connect` takes no cancel signal; `Connect.cancelled` is internal), `fetch.rs` for the download. Proposed fix: a cancel token in `Connector` that kills the spawned link and stops the download. `Dial` carries it.

## Where things are
- `Connector::connect` (connect.rs ~260) builds a private `cancelled: Arc<AtomicBool>` that only a declined askpass sets; `Connect::run` spawns through `RemoteTransport::spawn` (transport.rs), whose `Link` has `abandon()` (kill + reap).
- The download is `Download::archive` (fetch.rs ~215): `futures::executor::block_on(fetch_bounded(..))`. Race it with the token rather than changing fe-net.
- The upload is `Connect::upload` (connect.rs ~556).
- `Dial` and `ssh_dial` are in crates/fe-workbench/src/remote_window.rs (~60, ~965); PillAction::Cancel is handled there too.
- Test dialers in `src/tests/remote_window.rs` receive a `Dial`; adding a field doesn't break them. Don't edit tests/common/mod.rs in fe-remote-client (T2240 owns it): keep helpers in the new test file.

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- **The token.** `fe_remote_client::Cancel` (connect.rs): cloneable, sticky, with
  `cancel`, `is_cancelled`, a `cancelled()` future, and a crate-private
  `on_cancel` hook whose guard unregisters it. `Connector::connect_until(&cancel,
  on_state)` is the cancellable connect. `Connector::connect(on_state)` keeps its
  signature and calls it with a fresh token, because seven fe-remote-client test
  files outside the scope call `connect(on_state)` and `tests/common/mod.rs`
  builds `Connector` as a struct literal, so a field would break it too. The
  same goes for `Download::archive_until` / `release_until`: `fetch_verify.rs`
  builds `Download` as a struct literal.
- **How a blocked connect wakes.** fe-remote-client can't signal a pid (no
  rustix/libc dependency, and Cargo.toml is out of scope), and the child
  moves into the mux for the handshake. So `spawn_asking` (ssh.rs) gives the
  child **socket pairs** for stdin and stdout instead of pipes, and the `Link`
  carries a new `cut` (transport.rs) that shuts our ends down. A read or write
  blocked on the host then returns at once, during the probe, the upload or
  Mux::client's handshake. The connect thread then kills and reaps the child
  it owns: `Connect::finish` abandons instead of waiting once cancelled, and the
  mux abandons a child whose handshake failed. That avoids any pid-reuse race.
  The writer half shuts down on drop (`Stdin`), so the child still sees EOF
  while the cut's clone exists.
- **Review r1 (F1, F2).** The waits on the child and its stderr respond to
  the token: `Connect::finish` polls `try_wait` and kills and reaps at the
  cancel, and `stderr_ended` stops waiting. One hook per connect ends the log
  and runs the current link's cut. The connected/cancelled decision is
  `OnCancel::disarm`, made under the token's lock. If the cancel came first,
  a finished connection is aborted (cut, `wait_lost`, which kills the child,
  then `close` reaps it), not closed gracefully. `Log::end` checks, appends
  and ends under one lock. New tests cover cancelling after EOF, after an
  install error, at `Starting` and at `Connected`, plus a concurrent log test.
- **The prompt.** Abandoning drops the link's `keep`, the askpass Session,
  whose drop withdraws the prompt being asked (fe-git). The window's prompter
  closes its dialog on that withdrawal (`git_askpass::withdraw`).
- **Download / upload.** Each `fetch_bounded` races `cancel.cancelled()`, and
  the loser is dropped. fe-net closes the connection when its future drops.
  Before the cache write it checks the token again. The upload loop checks the
  token before each chunk, and drive abandons the link after a cancelled upload.
- **Log (C5).** A hook ends the log at the moment of the cancel with
  `cancelled`, and nothing after it is kept (`Log::end`).
- **Workbench.** `Dial.cancel`. `RemoteLink::disconnect` (Cancel, Disconnect,
  last window closing) cancels the dial in progress, and so does dropping the
  link. Once the cancelled dial ends, Show Log shows its log (ending
  `cancelled`), unless another connect has started. The window sign-in
  construction moved into `RemoteLink::sign_in`, so the C2 window test builds
  it as a connect does.
- **C2/C4 tests and GPUI.** GPUI runs the dial on the test thread, so a test
  dialer can't block while the test clicks Cancel. The C4 test therefore
  cancels through `run_action(PillAction::Cancel)` before letting the dial
  run, and the dialer then waits on its token. The C2 window test runs a real
  `Connector` on its own thread, over a test `RemoteTransport` that starts a
  real fe-git Session and asks on its socket in-process, with the window's
  `RemoteLink::sign_in`.
- **Reused:** fe-host's `LocalFs::write_atomic` (carried finding T398 F1 at
  fetch.rs:310: the hand-rolled `write_atomically` and `WRITES` are gone);
  fe-git's `Session`/`ask`/`Withdrawn`; `git_askpass::prompter`; the
  remote_window test helpers (`app`, `open_window`, `window_on`, `Served`, `draw`).
- **Copies to share (follow-up):** a third cancel token beside
  `fe_dap::launcher::LaunchCancel` (crates/fe-dap/src/launcher.rs:150) and
  `fe_lsp::launcher::LaunchCancel` (crates/fe-lsp/src/launcher.rs:288). None
  is reachable from fe-remote-client, and mine needs hooks. A shared one
  belongs in kiln-core. Also, the "draw until, in real time" test helper has
  copies in fe-workbench tests: `lsp_single_file.rs:132`, `lsp_quit.rs:179`,
  `debug_commands.rs:174`, `build_timeline_view.rs:217`, `tests/git_askpass.rs`
  (`wait_until`), and now `remote_connect_cancel.rs` (`until`). It belongs in
  fe-test-support, which is out of scope.
- **Not fixed: carried T398 F1 (fetch.rs:251, streaming progress).** This
  needs a streaming body from fe-net, and the spec says to race the token
  "rather than changing fe-net". It is left for a card whose scope includes
  crates/fe-net.
