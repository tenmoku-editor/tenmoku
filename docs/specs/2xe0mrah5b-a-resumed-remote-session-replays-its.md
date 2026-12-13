---
task_uid: "01m8vh3k7ky51qy32xe0mrah5b"
task: "T2336"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "While a session is detached its watches keep running and record changed paths in a dirty set; past PENDING_MOST (10,000) it becomes one Rescan (tests/watch_resume.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "On resume the client's watch gets that set as FsChange::Path entries (or the one Rescan), not a blanket Rescan; on a fresh session it still gets Rescan (crates/fe-remote-client/tests/remote_watch_resume.rs)"
    required: true
    manual: false
  - id: "C3"
    text: "Both modules' docs say so (remote/watch.rs no longer calls it phase 9's)"
    required: true
    manual: false
---

# A resumed remote session replays its watches' dirty paths instead of a Rescan (remote phase 9, D § 3, § 7)

# A resumed remote session replays its watches' dirty paths instead of a Rescan (remote phase 9, D § 3, § 7)

Split from T1991 (rev 4), part 8. D § 3: "Watches keep recording into a dirty-path set"; D § 7 On resume: "The session's watch dirty set comes back as `FsChange::Path` entries, or `Rescan` if it overflowed." Today remote/watch.rs re-watches on the next connection and delivers a Rescan.

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- The variant is `WatchOp::Resumable { root, key, received }`, not the
  `Rewatch { root }` of the respec plan. `key` tells two watches of one root
  apart. `received` covers batches sent into a link that was dying: without
  it they'd be lost with no `Rescan`, as the server can't tell what arrived.
  `Watch` is unchanged and still ends with its link.
- A watch keeps the last `PENDING_MOST` changes sent, for that replay. A
  client further behind than that gets a `Rescan`.
- A watch the client drops while the link is down is never cancelled: it
  records, within the same cap, until the session ends.
- Review 1, F1: each link of a session has a number, and only the latest
  one's requests take a watch up, rewinding and taking it over under one
  lock. F2 is left to the follow-up below: sharing the fixture means editing
  files outside the scope.
- Reused: `services/pump.rs` (`Mailbox`, `pump`), `send_batched`, and
  `remote/follow.rs`, whose `again` item became the `delivered` and `again`
  hooks on the op.
- Follow-up: `FakeWatch` now has three copies, which could move to the two
  crates' test support: `crates/tenmoku-server/tests/watch_service.rs:72`,
  `crates/tenmoku-server/tests/watch_resume.rs:27` and
  `crates/fe-remote-client/tests/remote_watch_resume.rs:27`. The first is
  outside this task's scope.
- `WatchOp::Resumable` has no round trip in
  `crates/fe-remote-proto/tests/body_roundtrip.rs` (outside scope); the
  resume tests send it over the wire.
