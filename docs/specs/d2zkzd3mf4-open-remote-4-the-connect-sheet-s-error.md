---
task_uid: "01ma2bsk6sewfhhqd2zkzd3mf4"
task: "T553"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "tests::remote_connect_errors::each_cause_shows_its_message_and_actions passes: a fake dialer failing with each ConnectError cause of design-system.md's table, and a second refused handshake, shows that cause's message and actions, with shield-alert for a changed host key and circle-x otherwise"
    required: true
    manual: false
---

# Open Remote 4: the connect sheet's error step, each of the nine causes and the second refused handshake with its icon, message and actions (Retry, Back, Show Log, Open Settings) (remote 5b) (Mac T2539)

# Open Remote 4: the connect sheet's error step, each cause with its message and actions

Part 4 of 6 split from T2056 (remote 5b; full slice: `rgt task show T2056`). Design § 2.4 and D § 4 (the error
texts); design-system.md "The Open Remote sheet", Errors. Builds on part 3's sheet.

## Change

In `remote_connect.rs`, a failed connect (`fe_remote_client::Failed { error: ConnectError, log }`) replaces the
status line with a 16 px `circle-x` in shinsha (`shield-alert` for a changed host key), the message, and the
cause's actions, the first one the default and Show Log on the left. The nine causes of design-system.md's table
(ssh failed, sign-in refused or cancelled, host key changed, unsupported host, no matching release, offline with
no cache, verification failed, host can't install, dev server another build) plus the second refused handshake
("…still refused the connection after reinstalling.", Back and Show Log). The heading stays the step's.

- **Retry** dials again; **Back** returns to Host with the field kept; **Show Log** opens the connection log as
  the pill's Show Log does (reuse its action, no copy); **Open Settings** opens the settings as the existing
  command does.
- Strings in `remote_connect.ftl`. ssh's own words in a message are small code.

## Tests

New file `crates/fe-workbench/src/tests/remote_connect_errors.rs` (declared in `src/tests/mod.rs`): a fake
dialer returns each cause.

## Rules (from T2056)

Read the decision sections named in `docs/decisions/j8wvgszah0-remote-development.md` and the design files
`docs/designs/remote-development.md` § 2 and § 3 and `docs/design/design-system.md` ("The Open Remote sheet")
before starting; they are the spec, this card cuts a slice of them. Do not widen --scope; if a file outside it
is needed, block and ask (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt).
New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes).
Tests drive connects through `crate::set_dialer` and reuse `src/tests/remote_window.rs`'s stand-ins
(`Served`, `neon`, `app`) and `src/tests/remote_connect_cancel.rs`'s askpass session helpers rather than
copies. Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

Reuse before writing: kiln-ui `TextField`/`text_input`, `List`, `Spinner`, `Button` (`.primary()`),
`IconButton`, `Tooltip`; the modal layer (`kiln_shell::ModalId`, as `git_askpass.rs` uses); the link and its
connect in `remote_window.rs` (no second connect path).
