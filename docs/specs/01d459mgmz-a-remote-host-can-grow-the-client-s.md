---
task_uid: "01m8te7wj24qtzfv01d459mgmz"
task: "T2308"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Requests from the peer past the accept cap (0 for a client that takes none) drop the link with a protocol error"
    required: true
    manual: false
  - id: "C2"
    text: "Unclaimed stream channels past a stated count, or their buffered bytes past a stated total, drop the link with a protocol error"
    required: true
    manual: false
  - id: "C3"
    text: "An ssh stderr line is cut at MAX_LINE bytes and memory stays bounded for a line with no newline"
    required: true
    manual: false
  - id: "C4"
    text: "A server-declared read or listing length past a stated cap is an error before memory is reserved"
    required: true
    manual: false
---

# A remote host can grow the client's memory without bound (untaken requests, unclaimed channels, an endless stderr line): cap each in fe-remote-proto's mux and fe-remote-client (security review 2 R2)

Security review 2 (2026-12-01), finding R2. Medium once remote windows open (T2055); library-only today.

## The gap

A hostile or compromised host speaks the server side of fe-remote-proto. Three places let it grow the client's memory without bound:

1. **Requests the client never takes.** A `Kind::Request` frame costs no credit and is queued (`crates/fe-remote-proto/src/mux/state.rs:553-579`, `st.accept.push_back(Incoming { … })`), each with a body up to `MAX_BODY` = 1 MiB (`frame.rs:26`) and a `Route`. Nothing in fe-remote-client calls `Mux::accept`.
2. **Channels the client never opened.** Data on any stream channel this side hasn't claimed opens an `Unclaimed` route (`state.rs:524-536`) that buffers up to that channel's own window; nothing caps how many such channels there are or their bytes in all.
3. **ssh's stderr.** `read_until(b'\n', &mut line)` with no length cap (`crates/fe-remote-client/src/connect.rs:516-522`); stdout is capped at `MAX_LINE` (:32).

## The fix

- A cap on requests waiting in `accept` (say 64) and on their bytes; past it the link drops with a protocol error. A client that takes no server-originated requests (today's) sets the cap to 0, so the first one drops the link.
- A cap on unclaimed stream routes (say 16) and on bytes buffered across them (say 8 MiB); past either, a protocol error.
- stderr lines are cut at `MAX_LINE` bytes; the rest of an over-long line is read and dropped.
- Server-declared lengths in fs replies (`crates/fe-remote-client/src/remote/fs.rs:162-173` read `len`, and the `list_dir`/`list_tree` vectors at :240, :276) are checked against a stated cap before reserving.

## Tests

New files: `crates/fe-remote-proto/tests/mux_accept_cap.rs` (a peer sending requests past the cap gets a protocol error; under it they queue), `crates/fe-remote-proto/tests/mux_unclaimed_cap.rs` (data on a 17th unclaimed channel drops the link), `crates/fe-remote-client/tests/stderr_line_cap.rs` (a 10 MiB line with no newline is logged cut, and memory stays bounded).

## Conflicts

T2248 (blocked, lent) is a flaky-test fix in fe-remote-proto's mux tests; this card adds new test files only and edits `mux/state.rs`.

## Implementation notes

- **Accept cap.** `Config::accept_cap` (default `Mux::ACCEPT_CAP` = 1024) and `Mux::ACCEPT_BYTES` (8 MiB). The spec says "say 64", but the server shares `Config::default()`, and a client may pipeline more than 64 requests before the server's accept loop is scheduled, so a 64 default could drop an honest link. The one production client, `Connector`, sets 0 (`client_config` in `connect.rs`).
- **Unclaimed streams.** `Mux::UNCLAIMED_CAP` (16) and `Mux::UNCLAIMED_BYTES` (8 MiB). Bytes count each event's own size too, so one-byte `Data` bodies can't multiply, and an `End`'s message, which costs no credit. A claim gives both back. An `End` or a `Cancel` alone takes a slot.
  More than 16 ptys or forwarded connections whose hosts speak first, all `Opened` before any is claimed, would drop an honest link. Each claim follows its own reply on its own thread, so that is a narrow window, but it is the cap's cost.
- **stderr.** `read_cut_line` reads and drops what is past `MAX_LINE`. The text is cut again after the lossy decode, since each bad byte becomes three.
- **fs replies.** `MAX_READ` = 512 MiB, fe-workbench's `LARGE_FILE_BYTES`, past which a local window maps the file rather than reading it. `MAX_LISTING` = 64 MiB of entries and names (some 800,000), checked before a batch is kept. `Trashed` batches are held to one record a path. All are errors (`FileTooLarge`, and `InvalidData` for the trash), not a lost link. These tests are in `remote/fs.rs`, as no fs test file is in scope.
- **Reused:** `RawPeer`, `accept_any`, `location` (fe-remote-proto's `testing`), `Host`/`no_prompts`/`States` (fe-remote-client's `tests/common`), `ChildTransport`. The test allocator in `stderr_line_cap.rs` is a fifth of its kind (`fe-remote-proto/tests/frame_bounds.rs:12`, `kiln-plugin/tests/process_stream.rs:30`, `fe-buffer/tests/history_trim_cost.rs:12`, `fe-vim/tests/alone/pattern_build_memory.rs:21`). A `#[global_allocator]` is per test binary; a shared type in fe-test-support is a possible follow-up.
- **Not covered, for a follow-up:** a peer that pings without reading fills the urgent queue with `Pong`s (`state.rs`, `Kind::Ping`), and `Credit` grants queue there too. Nothing caps that queue. Claimed channels' inboxes hold up to a window of bodies with no charge for each event, so one-byte bodies multiply there too. The search and watch replies' own accumulation wasn't in scope.
- **Failing before this change too**, under plain `cargo test` only (both pass under nextest, a process per test): `port_forward`'s `a_disconnect_drops_a_connection_still_opening` and `daemon_attach`'s `the_daemon_exits_its_linger_after_its_last_session`, each reproduced on the base sources.
