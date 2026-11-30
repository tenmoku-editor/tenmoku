---
task_uid: "01m8j8c2nj6mdkstte7x4n5kq2"
task: "T2222"
rev: 4
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "When Lsp::until (and so wait_item) times out in crates/fe-workbench/src/tests/lsp.rs, its panic message gives the status item's last text as well as the awaited one (done in 00710c45e)"
    required: true
    manual: false
  - id: "C2"
    text: "fe-lsp: a place that a failed launch's hand-back sets to Waiting still reports the instance it was on through route_servers, so sync_lsp reading route_servers after the hand-back still finds the lead (the cause in Implementation notes: server.rs:559 hand_over, server.rs:275 Places::forward, fe-workbench lsp.rs:1910)"
    required: true
    manual: false
  - id: "C3"
    text: "Regression test crates/fe-lsp/src/tests/route_after_failed_launch.rs: open with a launcher that returns NotFound, wait for the Stopped status (sent after the hand-back), then assert the lead's route_servers entry names the instance open returned. No sleep or test seam. It fails at base and passes with the fix"
    required: true
    manual: false
  - id: "C4"
    text: "scripts/ci-env.sh cargo nextest run -p fe-workbench --profile ci -E 'test(=tests::lsp::a_missing_python_server_says_how_to_install_it)' passes 20 times in a row, and cargo nextest run -p fe-lsp passes"
    required: true
    manual: false
---

# fe-lsp: a document whose server's launch fails at once loses its route, so the workbench shows no status item (a_missing_python_server_says_how_to_install_it stalls under load)

`fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it` failed once in the post-merge gate for stack 276 (run 01m8j63aasfkh926b1dy2c90rv, c4acf81fd, machine load around 60 to 100). It timed out after 61 s at crates/fe-workbench/src/tests/lsp.rs:562 with "timed out waiting for the item to read Some(\"pyright: stopped: pyright not found; install it with npm install -g pyright\")".

This is not caused by stack 276, which touches no LSP, settings or status bar code. Five reruns at c4acf81fd passed in 0.7 to 1.5 s. Across 260 earlier gate runs the test always passed, in 0.28 to 1.3 s.

The test can't depend on what's installed. Its launcher is the harness's fake `Switch`, which returns NotFound while `missing` is set, and `pinned` sets `lsp.python_server = "pyright"`. It passes with pyright and npm on the PATH.

Because the test normally passes in about a second, a 60 s wait means the item got stuck, not that the machine was slow. Some state never reached "pyright: stopped: ...". Possible causes include the trusted-settings read (`read_trusted_settings` / `apply_trusted_settings`, which drops a stale read by `trusted_read`/`generation`), the open of tool.py while the gate is shut being redone at the next frame, and the launch-failure event reaching `show_lsp_status`. The failing log doesn't say what the item read instead, so the cause can't be pinned yet.

Work:
- Make `Lsp::until`/`wait_item`'s timeout panic name the item's last text. For this test, also give the python fake's launches and the gate state if the harness can read them. The next failure will then show where it stopped.
- Look into the stall with that output, for example by running the test many times under load. If the cause is a production race, write it in Implementation notes and send the task back for a respec as a bugfix with a regression test. Don't fix production code under this chore.
- If the cause is in the test, for example it starts waiting before the trusted read has landed, fix it in the test file.

## Implementation notes

### Cause of the stall: a production race (needs a bugfix respec)

A server whose launch fails at once can hand its document back before the
workbench has read which server the document went to. The workbench then
never learns it, and shows no status item for that file.

1. `Workbench::sync_lsp` calls `manager.open`
   (crates/fe-workbench/src/lsp.rs:1898), which places the document on the new
   instance and starts its thread.
2. On that thread the launch returns NotFound. `carry.hand_over()`
   (crates/fe-lsp/src/server.rs:559) closes the command channel and forwards
   the opening; the send fails, so `Places::forward`
   (crates/fe-lsp/src/server.rs:275) sets the place to `Waiting`. Then
   `Stopped("pyright not found; …")` is sent.
3. `sync_lsp` then reads `manager.route_servers`
   (crates/fe-workbench/src/lsp.rs:1910, again at 1980). The manager's lock
   does not stop step 2, which takes only the routes lock. If step 2 has run,
   the lead's `placed` is `None`. `refresh_route` (lsp.rs:697) keeps only an
   instance it saw before, and there is none.
4. `show_lsp_status` finds the server through the lead's `placed`
   (`LspState::server`, lsp.rs:907), so it draws nothing, although the
   `Stopped` status was delivered.

`manager.open` does return the lead's instance "even if it has failed since",
but `sync_lsp` uses only its error.

In the app, the same timing would leave a missing server with no status item,
so no install hint, and `lsp.restart` and `lsp.show_log` would do nothing for
that file (`run_server_op` returns early), until something places the document
again.

### Evidence

The log of gate run 01m8j63aasfkh926b1dy2c90rv does not say what the item
read, so it cannot be matched beyond the awaited text and the 60 s timeout.
The same failure did happen again with the new message:

- Naturally, on clean source (00710c45e), the first run after a rebuild,
  1-minute load average 25 as it started and 34 after (nextest run
  08ab7f18-935e-4b58-9e34-ace11e8f756c):

  ```
  FAIL [  62.986s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
  timed out waiting for the item to read Some("pyright: stopped: pyright not found; install it with npm install -g pyright"); the item last read None; active server Some(None); python launches 0; launch hold (false, false, 0); handed python_server Some(Some(Pyright)); statuses [(ServerId(0), "pyright", Starting), (ServerId(0), "pyright", Stopped(Some("pyright not found; install it with npm install -g pyright")))]
  ```

- Forced, with a temporary, uncommitted
  `std::thread::sleep(Duration::from_millis(200))` in `sync_lsp` just before
  `owners.insert(route, buffer)`, between `manager.open` and
  `route_servers`: it failed with the same message, word for word.

Of the spec's suggestions: the trusted settings had been applied (`handed
python_server` is pyright), so no stale read was involved, and both statuses
reached the workbench, so the failure was not lost on the way;
`show_lsp_status` had no server to show it for. The test waits correctly, so
there is no test-side fix.

### For the bugfix

Not fixed here (chore; production code is out of scope).

- Fix in fe-lsp, so a place that went back to `Waiting` still reports the
  instance it was on through `route_servers`. Filling the lead from `open`'s
  returned id in `sync_lsp` is smaller, but leaves add-ons and later
  placements uncovered.
- From reading the code, not reproduced: documents placed later by
  `reconcile` (a settings reload, a trust grant) are read only at the next
  `sync_lsp`, a wider window. A first placement would show no item; a
  replacement would keep the older instance's status.
- A deterministic fe-lsp regression test for the first bullet's fix: `open`
  with a launcher that returns NotFound, wait for the `Stopped` status (sent
  after the hand-back), then assert the lead's `route_servers` entry still
  names the instance `open` returned. No sleep or seam is needed.

### Test change

`Lsp::until` (so `wait_item`) now ends its timeout panic with
`Lsp::standing`: the item's last text, the active buffer's server, the Python
fake's launches (0 while it is missing, as `Switch` refuses first), the launch
hold, the Python server last handed to the manager, and the delivered
statuses. The workbench's trusted-settings gate (`gate_open`) is private to
`crate::lsp`, so the harness cannot read it; the handed settings stand in.
Reused: `Lsp::item`, `Lsp::active_server`, `Hold`, `FakeServer::launches`,
`Workbench::lsp_handed` and `Workbench::lsp_delivered`.

### 20 runs in a row

`scripts/ci-env.sh cargo nextest run -p fe-workbench --profile ci -E 'test(=tests::lsp::a_missing_python_server_says_how_to_install_it)'`,
20 times at 00710c45e, 1-minute load average about 31 before and 28 after.
These followed the natural failure above; of those 21 runs on clean source,
that one failed. A passing set does not mean the race is gone.

```
 1  PASS [   0.530s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
 2  PASS [   0.509s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
 3  PASS [   0.873s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
 4  PASS [   0.835s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
 5  PASS [   0.540s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
 6  PASS [   0.644s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
 7  PASS [   0.603s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
 8  PASS [   0.577s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
 9  PASS [   0.536s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
10  PASS [   0.515s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
11  PASS [   0.522s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
12  PASS [   0.550s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
13  PASS [   0.694s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
14  PASS [   0.723s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
15  PASS [   0.532s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
16  PASS [   0.589s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
17  PASS [   0.632s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
18  PASS [   0.499s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
19  PASS [   0.520s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
20  PASS [   0.614s] (1/1) fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it
```

### Fix (revision 2)

An instance whose launch fails is noted in `Places::failed` before it hands
anything back (the launch error branch, and the unusable-workspace-folder one,
in crates/fe-lsp/src/server.rs). A place that waits because that instance has
gone is `Place::Waiting(Some(id))`, whichever of the hand-back or `prune` gets
there first, and `route_servers` reports `id` as `placed`. `lead_of`,
`servers_of` and `is_served` still count only real places. A document that
waits for another reason (a crash past its budget, a stop, trust, a lost path,
a moved root) names none, as before. A launcher that panics is not covered.

Reused or extended: `Places` and `Place::Waiting`; the test uses `manager`,
`Events::status` and `LocalLauncher`.

At bfbf53188 (the test without the fix) the regression test fails:
`left: [("missing", None)]`, `right: [("missing", Some(ServerId(0)))]`.

### Blocked: two tests outside the scope expect the old behaviour

Both want `route_servers` to name no instance for a primary whose launch
failed, which is what C2 changes. With the fix (full `fe-lsp` and
`fe-workbench`, `--profile ci`) 4535 tests passed and only these two failed:

- `fe-lsp::tests::add_ons::lead_unavailable::missing_primary_still_places_add_on`
  (crates/fe-lsp/src/tests/add_ons/lead_unavailable.rs): it waits for
  `route_servers(..)[0].placed.is_none()`. Update: wait for
  `lead_of(..).is_none()`, and give `assert_add_on_only` the expected failed
  instance (the one `open` returned; `None` in its two other callers).
- `fe-workbench::tests::lsp_add_ons::primary_that_cannot_start_keeps_path_owner_with_served_add_on`
  (crates/fe-workbench/src/tests/lsp_add_ons.rs:519): expect
  `(PRIMARY, true)`, and reword the comment above it.

With those updates as temporary, uncommitted edits, and the 200 ms delay back
in `sync_lsp`, both tests, the rest of `lead_unavailable`, the regression test
and `a_missing_python_server_says_how_to_install_it` passed (6 of 6).

The other way is to leave `placed` alone and add a `RouteServer` field for the
failed instance, which needs `sync_lsp` (crates/fe-workbench/src/lsp.rs) in
scope and departs from C2's wording.

At aa2d2f3ca, clean: the C4 workbench test passed 20 times in a row (0.40 to
2.36 s, machine load rising from about 80 to 180), and
`cargo nextest run -p fe-lsp` had 405 passed, 1 failed (the first test above).

### Revision 3: the two tests updated

Both are in scope now and expect a failed primary launch to keep its route, as
described above. At 71d2216c8, clean: the C4 workbench test passed 20 times in
a row, `cargo nextest run -p fe-lsp` had 406 passed (8 skipped),
`fe-workbench`'s `tests::lsp` and `tests::lsp_add_ons` modules had 21 passed,
and 20 stress iterations of the two updated tests and the regression test
passed. The lead reports that GitHub CI on main hit the same race.
