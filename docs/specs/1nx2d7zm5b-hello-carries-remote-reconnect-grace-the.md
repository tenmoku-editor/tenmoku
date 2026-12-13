---
task_uid: "01m9hgknwesxrtrr1nx2d7zm5b"
task: "T2476"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Hello gains reconnect_grace: Option\u003cu32\u003e (minutes), filled by Mux::client from a new mux Config.reconnect_grace (default None): test hello_grace::the_hello_carries_the_configs_reconnect_grace (fe-remote-proto, via testing::Peer::welcome); body_roundtrip's Hello strategy covers the field"
    required: true
    manual: false
  - id: "C2"
    text: "The daemon keeps each session's grace from the Hello that last attached it, clamped to 1-60 minutes, with None meaning Config.grace; expiry and the reaper's next wake read it. Tests: session_grace::each_session_ends_at_its_own_grace (two sessions, 1 min and None, one daemon, ManualClock) and session_grace::a_grace_outside_one_to_sixty_minutes_is_clamped"
    required: true
    manual: false
  - id: "C3"
    text: "A remote window's connect sends user settings' remote.reconnect_grace: unit test remote_window::reconnect_grace_tests::the_connect_config_carries_the_setting (a pure fn from minutes to the Connector's mux Config)"
    required: true
    manual: false
  - id: "C4"
    text: "Existing fe-remote-proto tests, tenmoku-server handshake, daemon_attach and pty_resume, and fe-remote-client tests pass"
    required: true
    manual: false
  - id: "C5"
    text: "A Hello body with extra trailing bytes and another build gets Refused naming the build mismatch, not a decode error: test hello_grace::a_longer_hello_from_another_build_is_refused"
    required: true
    manual: false
---

# Hello carries remote.reconnect_grace; the daemon applies it per session

T2333 review F2 (high, pre-existing): remote.reconnect_grace (fe-config remote_settings.rs, minutes 1-60) never reaches the daemon, and server.rs uses Config.grace for every session. Add the field last in Hello. remote_window.rs reads it beside remote.dev_server (~374) into the Dial, then into the Connector's mux Config. Session stores it; expire (~460) and the next-wake min (~503) read it. lib.rs: the Config.grace docs say it is the default when the Hello names none.
Hello literals on main today: mux/mod.rs:217, testing/mod.rs:140, and in tests/: stream_resume.rs:49 and :1426, mux_credits.rs:314, mux_heartbeat.rs:332, body_roundtrip.rs:104, mux_handshake.rs:115, frame_garbage.rs:18. Re-run `rg -n 'Hello \{' crates` once T2333 and T2334 land. If a literal shows up outside the scope, stop for a respec.

Requested by helium's lead (T901 = Mac T2333), 12-10 17:30Z.

## Compatibility (lead decision, 12-13)

Remote has not shipped, so no dev_server older than this change is deployed anywhere that matters: add `reconnect_grace` as the last field of `Hello`, with no shim for pre-change servers. From this change on, a Hello that grows must still get a `Refused` on a build mismatch: the server decodes a `HelloHead { protocol, build }` prefix of the body first (ignoring the bytes after it), refuses on a protocol or build mismatch, and only then decodes the full `Hello`. `frame.rs`'s body check for `Kind::Hello` (~266) must accept a body that a head decode reads (it may check the head only). Test: a Hello body with extra trailing bytes and a different build gets `Refused` naming the build mismatch, not a decode error.

## Implementation notes

- Proto: `Hello.reconnect_grace: Option<u32>` is last; `mux::Config.reconnect_grace` (default `None`) fills it. `control::HelloHead { protocol, build }` is `pub(crate)` (fe-remote-proto's lib.rs is outside scope, and nothing outside the crate needs it). `frame::body_prefix` decodes it ignoring trailing bytes; `check_body` checks only the head for `Kind::Hello`, and `server_handshake` refuses on the head before the strict full decode.
- Daemon: `Session.grace` is set on create and on each resume from `Shared::grace(hello)` (clamped to `MIN_GRACE`..=`MAX_GRACE`, new pub consts in lib.rs; `None` → `Config.grace`); `expire` and `next_deadline` read it. `tenmoku_server::serve` (one session, nothing can resume it) uses `Shared::fixed_grace`, so it keeps ending sessions at once whatever the Hello asks; `Shared::new` (daemon.rs, out of scope) is unchanged in signature.
- Client: `Dial.reconnect_grace` is read beside `remote.dev_server`; `connect_config(minutes)` builds the Connector's mux Config. A `reconnect_grace(cx)` helper now also serves the window's own grace timer, its fallback being `RemoteSettings::default()` rather than a literal 10.
- C1's test reads the Hello through `testing::RawPeer::welcome` (the crate's raw peer; there is no `Peer`).
- Reused: `testing::RawPeer`/`accept_any`/`location`, tenmoku-server `tests/common` (`run_daemon`, `handshake`, `socket_link`, `client_config`).
- Pre-existing flake: `daemon_attach::the_daemon_exits_its_linger_after_its_last_session` fails `!lock_held` about 2 runs in 3 under plain `cargo test` (tests share one process) on base 8086ba3 as well; not under nextest.
