---
task_uid: "01m93yzr8m2ge2a2mq152kyvvx"
task: "T827"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "cargo nextest run -p fe-remote-client --test port_forward passes"
    required: true
    manual: false
  - id: "C2"
    text: "50 consecutive runs of the whole port_forward binary pass while another full fe-remote-client test run loads the machine"
    required: true
    manual: false
---

# Flaky tests: fe-remote-client port_forward closing_the_window_ends_a_half_closed_connection_short_of_credit (reset beats cancel) and two_mapped_settings_keep_each_others_ports_in_either_order (ports race across parallel tests)

Flaky tests in `fe-remote-client::port_forward` (crates/fe-remote-client/tests/port_forward.rs):

- `closing_the_window_ends_a_half_closed_connection_short_of_credit` failed the helium sync gate of mac 31e932998 (run 01m93xzwas37611zwzzaxg689q). port_forward.rs:738 asserted `Cancelled` and got `Error(IoError { kind: Other, "Connection reset by peer (os error 104)" })`. Alone it passed 100/100, so the peer's reset can race the window close and win.
- Running the whole port_forward binary 40 times on the same tree, `two_mapped_settings_keep_each_others_ports_in_either_order` failed 5 times, and `fallback_never_takes_an_explicit_ports_neighbour` and `remote_ports_are_forwarded_on_every_connect` once each. The whole binary failed 4 of 30 runs. That points at port choice or loopback races between tests running in parallel in one process (compare T803 / Mac T2356, a stray loopback connect).

Find each race and fix it. A test-only fix needs no regression test; prove it with repeated runs (the whole binary 50 times while another full fe-remote-client run loads the machine). If the cause is in production code (the reset racing cancel in src/), say so in Implementation notes and add a regression test. This card is batched to Mac as a flake fix.

## Implementation notes

Four races.

- **Reset beats cancel (production, `fe-remote-proto/src/relay.rs`).** `Relay::close` (and a peer's cancel or a lost
  link) shuts the socket both ways. Data from a program still writing then draws a reset, which the reading thread's
  `read` could return before it saw the EOF; it reported `Error(reset)` where the EOF path reports `Cancelled`. A read
  error on a connection already dropped now ends `Cancelled` too. Regression test:
  `fe-remote-proto::relay_close closing_a_relay_whose_program_is_still_writing_ends_cancelled`; without the fix it
  failed in 5 of 5 runs, at the first to tenth close.
- **Port choice (test, `port_forward.rs`).** `adjacent_pair` stepped by 2 but used 3 ports, so one caller's fallback
  port was the next caller's first. `free_port` gave back an ephemeral port, which the system could hand out again
  before the forward listened on it (`remote_ports_are_forwarded_on_every_connect`). The long-run test searched the
  same range as `adjacent_pair`. Both helpers now draw from `reserve`: never-reused ports below the ephemeral ranges,
  in blocks a process claims by holding their first port; the long run moved past the blocks.
- **The last port, across processes (test).** Found under load: two runs of
  `a_remote_port_that_cant_listen_is_reported_and_retried_on_the_next_connection` at once, one binding 65535 between
  the other's release and retry. They now take turns by holding port 19999.

- **A stray connection to the host app (test).** Found under load as a hang in
  `a_disconnect_removes_every_listener_and_connection`: `fetch_verify::with_no_cache_and_no_network_the_download_fails`
  sent its HTTP request into this binary's host-app listener, and `connect` took any first byte for the relayed
  connection's, then read with no timeout. `connect` now takes only the connection that sends its `?`, and its reads
  time out.
- **Follow-up, outside scope.** The other side of that: `with_no_cache_and_no_network_the_download_fails`
  (`crates/fe-remote-client/tests/fetch_verify.rs:377`) lets an ephemeral port go and expects it to refuse, so it fails
  ("invalid HTTP version parsed") when something else is given the port.

Proof (helium, 24 cores): the whole `port_forward` binary 1000 times in a row, all passing, while
`cargo nextest run -p fe-remote-client` looped beside it (51 full runs, none failed).

Scope was widened (respec) to `relay.rs` and its new test. Reused the test file's `eventually`; `reserve` replaces
`adjacent_pair`'s own cursor rather than adding a second allocator.
