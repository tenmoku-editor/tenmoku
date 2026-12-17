---
task_uid: "01ma1vfgteckqzxzpffdf7ejkx"
task: "T551"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "tests::remote_connect::host_step passes: the sheet opens 520 px wide on the Host step; typing lists part 2's suggestions with HostName and source; Tab takes a row; Connect is off on an empty field; a malformed value shows Not an ssh host until the field changes"
    required: true
    manual: false
  - id: "C2"
    text: "tests::remote_connect::connecting_lines passes: a fake dialer reporting each step shows, in order, Connecting to neon…, Waiting for you to sign in to neon (the line the sheet holds while a prompt is up; the sheet and the real sign-in prompt drawn together is carried to a follow-up), Checking neon…, Downloading … 43% and Installing on neon… 60% each with the bar, Verifying…, Starting tenmoku-server…; a first connect shows the footnote"
    required: true
    manual: false
  - id: "C3"
    text: "tests::remote_connect::esc_cancels_the_connect passes: Esc while connecting fires the dial's cancel and closes the sheet; Back from Connecting cancels and returns to Host with the field kept; a link no window uses is closed"
    required: true
    manual: false
---

# Open Remote 3: the connect sheet, 520 px, with its Host step (completion, Not an ssh host) and Connecting step (the seven status lines, the shared progress bar, the first-connect footnote); Esc cancels the connect, Back returns a step (remote 5b) (Mac T2538)

# Open Remote 3: the connect sheet with its Host and Connecting steps

Part 3 of 6 split from T2056 (remote 5b; full slice: `rgt task show T2056`). Design § 2, § 2.1, § 2.2 and § 3
(footnote); design-system.md "The Open Remote sheet" (Host, Connecting, Buttons). Uses part 1's prompt and part
2's suggestions. Errors are part 4, the Folder step and the `remote.open` command part 5: until then the sheet is
opened by `pub(crate)` code (tests), not by users.

## Change

New `crates/fe-workbench/src/remote_connect.rs`, strings in a new `l10n/en-US/remote_connect.ftl` registered in
`l10n.rs`:

- **The sheet**: a modal over the current window, 520 px, as the design system draws it; heading names the step;
  buttons right-aligned, default last, Back / Show Log on the left. Esc cancels whatever is in flight and closes.
  Back returns a step.
- **Host**: the field with its placeholder, part 2's suggestions in a completion list under it (server glyph,
  host, HostName muted, source at the right; at most eight rows before it scrolls); ↑ ↓ move, Tab or Enter
  takes a row, Enter again connects. Connect is off until the field has text. A malformed value shows "Not an
  ssh host" under the field until it changes. A connect by typing records the host in part 2's typed history.
- **Connecting**: a spinner and one status line through the seven states of design § 2.2 ("Connecting to
  neon…", "Waiting for you to sign in to neon", "Checking neon…", "Downloading tenmoku-server 0.3.0 for
  linux-x86_64… 43%", "Verifying…", "Installing on neon… 60%", "Starting tenmoku-server…"), the first refused
  handshake's "Reinstalling…" line, and on a first connect the footnote with Learn more. The 72 × 4 px bar under
  the line at Downloading and Uploading is `operations_status.rs`'s bar, factored to a shared `pub(crate)` fn,
  not a copy.
- **The connect** goes through `remote_window.rs`'s link and `Dial` (no second connect path), with the sheet's
  window taking ssh's prompts. The fine steps come from `fe_remote_client`'s connect `State` and fetch
  `Fetching`: add a way for `Dial` to report them alongside `on_state` (e.g. a new field), keeping
  `on_state(PillState)` so existing test dialers compile unchanged. Esc or Back from Connecting cancels the
  dial's `cancel`; a link no window uses closes. Once connected the sheet waits for part 5's Folder step.

## Tests

New file `crates/fe-workbench/src/tests/remote_connect.rs` (declared in `src/tests/mod.rs`): a fake dialer
reports each step and holds; tests open the sheet through its `pub(crate)` entry.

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

## Implementation notes

- **The sheet** is `remote_connect.rs`'s `ConnectSheet`, a `kiln_shell::ModalView` shown as `REMOTE_CONNECT` in
  the window's modal layer, opened by `open_connect_sheet` (`pub(crate)`, `#![allow(dead_code)]` until part 5's
  `remote.open` calls it). A `Sheets` global holds each window's sheet while the layer doesn't.
- **Focus and the one-modal layer.** The layer hides a modal whose focus handle loses focus, and a `Button`
  takes focus on a click, so the sheet's own handle (the one the layer watches) never holds focus itself: the
  step's element under it does (the Host field, or the Connecting body). A failed connect puts focus back in
  the field. Esc closes the sheet in one press, the completion list showing or not.
- **The sign-in prompt** is `git_askpass.rs`'s `CredentialPrompt`, in the same one-modal layer: it replaces the
  sheet while it's up (the sheet's line is "Waiting for you to sign in to neon" meanwhile, as the design
  system's table has it: "the sign-in prompt is up"), and the sheet shows again once it goes. A prompt the
  user cancels (Esc) is told to the link (`Report::SignInCancelled`, from a wrapper around the dial's sign-in
  answer; a prompt the connect withdraws isn't), and the sheet takes it as its own Esc: the dial is cancelled
  and the sheet closes. Drawing the sheet's status under the prompt would need the modal layer (kiln-shell) or
  the prompt (`git_askpass.rs`) to stack, both outside this card: a follow-up if the Mac design wants both seen.
- **The connect** is the link's: `remote_window::connect_for_sheet` makes or finds the host's link, adds the
  sheet's window and workbench to the link's `sheets` (so `RemoteLink::sign_in` asks there), and calls the
  link's own `connect`; a link waiting between reconnect attempts tries at once instead (`reconnect_now`),
  resuming its session, rather than starting a fresh one. `leave_from_sheet(link, window, cancel)` removes
  only that sheet: an explicit Esc, Back or Cancel (`cancel`) stops the dial under way, whichever started it
  and whoever else uses the link, which stays for them; a passive leave (the connect ended, the window went)
  doesn't. A link no window and no other sheet uses is closed and goes. A remote window closing keeps a link a
  sheet still uses, and a redial asks for sign-in in a window or sheet window still using the link. The
  handshake's path is a pasted `ssh://` form's folder, else `/` (the server only logs it; part 5's Folder step
  opens the window on the folder chosen).
- **Fine steps**: `Dial` gains `on_step: Arc<dyn Fn(ConnectStep)>` beside `on_state`; `ConnectStep` is
  `State(fe_remote_client::State)` or `Fetching { version, asset, fetching }`. Both go down one report channel,
  so their order holds. The link keeps the latest step and whether the connect installs (probe missing, a
  download or an upload), which the footnote reads. `ssh_dial` reports both. The sheet's line is the step's,
  but "Waiting for you to sign in" while the pill is Needs sign-in, and the pill's state for a dialer that
  reports no steps.
- **Typed history** records the parsed host (`me@neon:2222` for a pasted `ssh://me@neon:2222/srv/app`), through
  `record_typed_host`, which holds a lock over the load, record and save so two windows' connects keep both.
- **Reused**: kiln-ui `TextField`, `Button` (`.primary()`, `.disabled`; a ghost one for Learn more, so it's
  reachable and clicks from the keyboard), `nav_key` for the list's keys, `Spinner`, `ListRow`/`RowState::option`
  for the completion rows, `IconRef`; `toast::card_look` for the surface; `operations_status.rs`'s bar, now
  `progress_bar` (`pub(crate)`) used by both; `remote_window::percent` (now `pub(crate)`); `recent_picker::load`;
  part 2's `suggestions`, `parse_host` and `TypedHistory`; `remote_window::run_action` for Show Log. The rows
  are a `uniform_list` of the sheet's, not a `kiln_ui::List`: a `List` focuses itself on a click, which would
  take focus from the field (kiln-shell's `Picker` keeps its own rows for the same reason).
- **Tests** open the sheet over a local window (`tests::open`), so they don't reuse `remote_window.rs`'s `app`,
  which inits the app as `open` does; they reuse its `Served`, `neon`, `open_window` and `connect_remote`.
  A dial that must hold runs on a thread of its own (`remote_window::dial_on_threads`, test-only: a test's
  background work runs on the test's thread, which a waiting dialer would stall). The test waits for it with
  the executor parked (`block_test` on a channel, or on an entity's notify), so nothing sleeps. C2's dialer
  holds at each step while the test draws and checks the line, the drawn bar's fill and the footnote, and asks
  a real sign-in through the window's askpass, answered by typing into the prompt; it then connects through
  `Served`'s dialer (`remote_window::current_dialer`, test-only). C3's dialer waits on `Cancel::cancelled()`
  after it starts, and Esc, Back and Esc on the prompt each cancel it while it runs.
  `remote_connect_cancel.rs`'s `Asking` and `until` are private to that file, outside this card's scope, so
  the prompt is raised through the dial's own `SignIn` rather than an ssh-like transport.
- **F1/F6 (sheet drawn under the real sign-in prompt) carried to a follow-up.** Lead decision (option c): C2
  is narrowed in rev 2 to the line the sheet holds while the sign-in prompt is up, which `connecting_lines`
  asserts with the real askpass prompt showing; drawing the sheet and `git_askpass.rs`'s `CredentialPrompt`
  together goes to a follow-up Mac card. No scope widening here.
- **Left for later parts**: errors (part 4; a failed connect goes back to Host, the link's notice saying why),
  the Folder step and `remote.open` (part 5). Learn more opens `help_links::documentation()`, the docs root,
  as no remote page exists yet.
