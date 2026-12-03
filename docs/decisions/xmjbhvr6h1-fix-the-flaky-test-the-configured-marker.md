# T802: flaky `the_configured_marker_follows_configuration_done_not_an_early_stop`

## Cause
A race in the test, not in fe-dap. The early `stopped` event makes the session
fetch `threads` for the stop. The test released the held `configurationDone` as
soon as it saw `State(Stopped)`, which the session emits before that fetch is
answered. The release usually reaches the fake before the `threads` request
does. Under load it can come after, and the fetch's `Threads` event then
precedes `Configured`, where the test took it for the startup baseline. fe-dap
may emit a stop's threads before configuration completes, so that order is
legitimate.

## Fix (test code only, `crates/fe-dap/tests/configuration_complete.rs`)
Read events up to the stop fetch's `Threads` before releasing, so the next
`Threads` can only be a later one. The check that `Configured` has not been
told by then covers the same events and that one.

## Evidence (helium, 24 cores, load average 17-18)
- Reproduction: a 200 ms sleep before `fake.release()` made the old test fail
  with `Threads(..)` where `Configured` was expected. The fixed test passes
  with the same sleep.
- `cargo nextest run -p fe-dap --test configuration_complete --retries 0`, 20
  consecutive runs: 20/20 passed.
- Alongside, in a loop for the whole of those runs:
  `cargo nextest run -p fe-dap --retries 0 --no-fail-fast -E 'not binary(configuration_complete)'`.
  13 runs, each 209 passed, 2 skipped.
