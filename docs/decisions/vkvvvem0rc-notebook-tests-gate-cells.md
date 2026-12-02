# T793: notebook tests hold cells on a gate file, not a sleep

`run_below_queues_cells_in_order_and_shows_states` and
`revoking_trust_stops_the_kernel` polled for a real kernel's "Running…" /
"Queued" state while the cells held it with `time.sleep(0.3..0.5)`. Under load
the poll (a draw plus a 10 ms sleep) could run past the sleep, so the state
was gone before the test looked.

Fix (test code only, `crates/fe-workbench/src/notebook_tests.rs`): the held
cells loop on `os.path.exists('release')` in the kernel's folder. The test
writes `release` once it has seen the states (run_below), or where a later step
waits for a run to finish (revoking_trust); the linked-file step removes it
first so that cell holds again. Line counts per cell are unchanged.

## Evidence

Run with the full `cargo nextest run -p fe-workbench` suite going alongside
(load average ~45 throughout), 20 consecutive runs of
`-E 'test(=notebook_tests::run_below_queues_cells_in_order_and_shows_states) | test(=notebook_tests::revoking_trust_stops_the_kernel)'`:
all 20 reported `2 tests run: 2 passed`.
