---
task_uid: "01m8gwqenfb73eapxf7pgad1bs"
task: "T467"
rev: 2
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "a_preview_build_in_a_34_byte_home_listens_under_the_cache (tests/paths.rs) fails at base and passes: build 0.3.1-preview.1+ab12cd34ef56, 34-byte home, no runtime dir, dir under \u003chome\u003e/.cache/tenmoku-server and socket under 104 bytes"
    required: true
    manual: false
  - id: "C2"
    text: "tests/paths.rs: a 0.3.0 and a preview build under one home get distinct socket, lock and log paths with and without a runtime dir; the existing paths.rs tests pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "bootstrap.sh pruning keeps an install with a lock at the new name or the old \u003cbuild\u003e/run/\u003cbuild\u003e.lock (new test in tests/bootstrap.rs writes the old path literally); existing bootstrap tests pass"
    required: true
    manual: false
  - id: "C4"
    text: "paths.rs module doc and docs/decisions/4y9cwyhysf-tenmoku-server.md describe the new layout"
    required: true
    manual: false
---

# tenmoku-server: name the build once in the cache socket path, so preview builds keep homes up to 34 bytes off the /tmp fallback (T2183 follow-up)

Follow-up to T2183 (0.3.1-preview.1 bump). Its finish gate failed in
crates/tenmoku-server/tests/daemon_attach.rs
`without_a_runtime_dir_the_daemon_listens_under_the_cache`. T2183 fixed only
the test (a shorter temp home); this card fixes the product.

## The bug

`Paths::new` (crates/tenmoku-server/src/paths.rs), with no `XDG_RUNTIME_DIR`,
puts the daemon in `<home>/.cache/tenmoku-server/<build>/run/` and `in_dir`
names the files `<build>.sock|.lock|.log`. So the socket path holds the build
ID twice: `<home>` + 23 + `<build>` + 5 + `<build>` + 5 bytes, and it must be
under `SOCKET_PATH_MAX` (104, macOS `sun_path`) or the server falls back to
`/tmp/tenmoku-server-<uid>/`. A 0.3.0 build ID (`0.3.0+ab12cd34ef56`) is 18
bytes, so homes up to 34 bytes kept the cache socket. A preview build ID
(`0.3.1-preview.1+ab12cd34ef56`) is 28 bytes, so now only homes up to 14
bytes do: on preview builds nearly every real home (`/home/<user>`,
`/Users/<user>`, any temp home) silently uses `/tmp`, which a reboot or tmp
cleaner clears under a long-running daemon.

## The fix

Name the build once in the cache path. Recommended: keep the per-build dir
`<home>/.cache/tenmoku-server/<build>/run/` (so `Paths::dir` and the existing
`without_a_runtime_dir_the_files_go_under_the_builds_cache` and daemon_attach
assertions stay true, and pruning an install still takes its run folder with
it) and give the files in that per-build dir a short fixed stem (e.g.
`daemon.sock`, `daemon.lock`, `daemon.log`). The shared folders,
`$XDG_RUNTIME_DIR/tenmoku/` and `/tmp/tenmoku-server-<uid>/`, keep
`<build>.sock|.lock|.log` unchanged, since there the name is what keeps two
builds apart. Another layout (e.g. a hash) is fine if it meets the same
criteria. Must hold:

- A preview build ID with a home of up to 34 bytes keeps its socket under
  the cache (the 0.3.0 budget), and the socket path is under 104 bytes.
- Two different builds under the same home and runtime dir never share a
  socket, lock or log path (no cross-build attach); the same build always
  gets the same paths (attach by build ID still works).
- The `/tmp` fallback still applies to a home too long for the new layout.
- crates/fe-remote-client/src/bootstrap.sh's prune check (the `for f in
  "$r/$i.lock" "$HOME/.cache/tenmoku-server/$i/run/$i.lock" ...` line) finds
  the new lock name AND still the old `<build>/run/<build>.lock`, so an
  install whose daemon was started by an older build of the server is never
  pruned under it. Update the bootstrap.rs doc comment if it describes the
  lock location.
- Update the layout in paths.rs's module doc and in
  docs/decisions/4y9cwyhysf-tenmoku-server.md (lines ~23-24).

## Tests

- Regression (fails at base, base API only), new test in
  crates/tenmoku-server/tests/paths.rs:
  `a_preview_build_in_a_34_byte_home_listens_under_the_cache`. Build
  `0.3.1-preview.1+ab12cd34ef56`, home `/home/` + 28 `m`s (34 bytes), no
  runtime dir. Assert `paths.dir.starts_with(<home>/.cache/tenmoku-server)`
  with a bare `assert!` or `assert_eq!` (no custom-message `assert!`) and
  `paths.socket.as_os_str().len() < 104`. At base the socket path is 123
  bytes, so it falls back to `/tmp` and the first assertion fails.
- In the same file: a 0.3.0 build and a preview build under one home get
  distinct socket, lock and log paths, both with and without a runtime dir.
- crates/fe-remote-client/tests/bootstrap.rs: pruning keeps an install with
  a lock at the old `<home>/.cache/tenmoku-server/<build>/run/<build>.lock`
  path (written literally, not through `Paths`). The existing
  `pruning_keeps_a_build_whose_lock_file_is_left` (through `Paths`) still
  passes.

Out of scope: daemon_attach.rs (T2183 owns it, and its assertion on
`paths.dir` holds under the recommended layout); XDG_CACHE_HOME handling.
