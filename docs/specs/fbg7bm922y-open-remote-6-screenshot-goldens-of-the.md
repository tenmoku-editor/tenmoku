---
task_uid: "01ma01ypbrae8rcvfbg7bm922y"
task: "T2541"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "The screenshots example draws remote_connect_host, remote_connect_uploading, remote_connect_folder and remote_connect_error and they match their goldens, made on macOS; the existing remote_pill goldens still match"
    required: true
    manual: false
---

# Open Remote 6: screenshot goldens of the connect sheet's Host, Connecting (Uploading) and Folder steps and the ssh-failed error, made on macOS (remote 5b)

# Open Remote 6: screenshot goldens of the connect sheet's Host, Connecting (Uploading) and Folder steps and one error, made on macOS

Part 6 of 6 split from T2056 (remote 5b; full slice: `rgt task show T2056`). Builds on parts 3 to 5.

## Change

Scenes in the screenshots example beside the remote pill's (`examples/screenshots/remote_scene.rs`, listed in
`scenes.rs` and `main.rs`, as T2055 added its pill scenes), drawing the sheet over a fake dialer and host:
the Host step with its completion list open, Connecting at Uploading with the bar, the Folder step with
folders over dimmed files, and the ssh-failed error. Goldens made on macOS:
`golden/remote_connect_host.png`, `golden/remote_connect_uploading.png`, `golden/remote_connect_folder.png`,
`golden/remote_connect_error.png`. The example is another crate: if it can't reach the sheet through `remote.open` and `crate::set_dialer`, add a
`#[doc(hidden)] pub` scene hook in `remote_connect.rs` (re-exported from `lib.rs`), nothing more. A drawing fault
found here is a follow-up card, not a fix in this one.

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

- Reused: `Goldens`, `write_project`, `use_theme`; `capture_built` now wraps `capture_driven`, which
  types into the open window; `title_bar` became `top_band`; `set_host_files` is now the hidden `pub` hook
  (so no golden reads the user's `~/.ssh/config`).
- GPUI's test dispatcher runs a dialer on the drawing thread, so it can't be held at Uploading: the fake
  reports the upload, fails, and `show_connect_under_way` draws the connect as still going.
- `remote_scene.rs`'s `session()` repeats `src/tests/remote_window.rs`'s, which is `cfg(test)` and out of an
  example's reach. A shared one would go in a test-support module of fe-workbench.
- Possible drawing fault, for a follow-up: on Connecting, "Learn more" sits centred under the
  left-aligned footnote (`remote_connect_uploading.png`).
