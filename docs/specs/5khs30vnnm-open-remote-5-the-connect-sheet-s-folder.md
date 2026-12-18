---
task_uid: "01ma2bsqe0zdpgj85khs30vnnm"
task: "T554"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "tests::remote_connect_folder::folder_step_lists_and_completes passes: the path starts at the remembered path or else the remote home folder; after a 150 ms pause (or Tab) it completes a directory name with one listing request; the list shows folders, then files dimmed and not choosable; → enters a folder, Backspace on an empty segment goes up; hidden entries show after a ."
    required: true
    manual: false
  - id: "C2"
    text: "tests::remote_connect_folder::open_uses_an_empty_window passes: Open in a window with no root and no tabs opens the remote window on the same link (one connect) and closes the empty window (reusing that window's own handle in place is follow-up T558, needing a replace-root opener in crates/fastedit/src/main.rs); in a window with a folder it opens a new window; Cancel closes the link unless another window uses it"
    required: true
    manual: false
---

# Open Remote 5: the connect sheet's Folder step (path completion from the host, folders over dimmed files) and Open in this window when empty else a new one, and File > Open Remote… (remote.open) in the menu and palette (remote 5b) (Mac T2540)

# Open Remote 5: the connect sheet's Folder step and Open, and File > Open Remote… (remote.open) in the menu and palette

Part 5 of 6 split from T2056 (remote 5b; full slice: `rgt task show T2056`). Design § 1 (File › Open Remote…),
§ 2.3; design-system.md "The Open Remote sheet", Folder. Builds on parts 3 and 4; this part makes the sheet
reachable.

## Change

- **Folder** ("Open Folder on neon"): a path field prefilled with the remembered path (a pasted
  `ssh://host/path`) or else the remote `$HOME`, completing directory names from the host after a 150 ms pause
  or on Tab, one listing request each, the row spinner at its right after 150 ms. Under it a 10-row list: folders
  first, then files dimmed and not choosable. → or a double click enters a folder, ← or Backspace on an empty
  segment goes up, hidden entries stay hidden until a `.` is typed. A failed listing shows its error in the
  list's place. Listings go through the link's connection (`RemoteHost`'s files), off the UI thread.
- **Open** opens the folder on the same link (no second connect): in the current window if it is empty (no
  root and no tabs), else a new window, through `remote_window.rs`'s ways in. **Cancel** closes the connection
  unless another window already uses it. Back returns to Host.
- **`remote.open`** "Open Remote…": in the palette and in the File menu after Open Folder
  (`crates/fe-keymap/menus/fastedit.toml`, its title in `keymap.ftl`, the menu table in `fe-keymap/tests/l10n.rs`),
  opening the sheet on the current window. `docs/user/src/reference/commands.md` regenerated.

## Tests

New file `crates/fe-workbench/src/tests/remote_connect_folder.rs` (declared in `src/tests/mod.rs`) over
`Served`'s fake host. `command_catalog_tests.rs` and `typed_command_ids_tests.rs` list the command.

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

- Folder step in `remote_connect.rs` (`Step::Folder`, `Folder`): reused kiln-ui
  `TextField` (its `text_field::{Left, Right, Backspace, …}` actions intercepted
  in the sheet's capture phase), `ListRow`/`RowState::option`, `nav_key`,
  `Spinner`, `Button::primary`, `folder_icon_ref`/`file_icon_ref` with
  `ui_theme().folder_icon` (as `start_page.rs` draws them), and the modal
  layer as parts 3 and 4 did. Listings go through the link's `RemoteHost`
  (`RemoteLink::ready_host`, now `pub(crate)`), off the UI thread; the home
  folder is `$HOME` read through its process host.
- Open goes through `remote_window::open_from_sheet` → the app's opener
  (`open_window`), joining the link with no second connect. Design point: a
  window's hosts, its terminal's pty host, its search panel's hosts and whether
  it offers the AI panels are fixed when it opens (`Workbench::with_location`,
  `Workbench::is_remote`), so an empty local window can't become the remote one
  in place. "Use the empty window" therefore opens the remote window through
  the opener and then closes the empty one, as `settle_file_window` closes a
  window it no longer needs; on platforms that cascade new windows it lands a
  little offset. Doing it truly in place needs an opener that builds the remote
  workbench into an existing window (`Window::replace_root`) in
  `crates/fastedit/src/main.rs`: follow-up T558.
- Home folder: the handshake's Welcome carries none and the daemon runs in `/`,
  so Folder reads `$HOME` once through the link's process host
  (`/bin/sh -c 'printf %s "$HOME"'`), off the UI thread, falling back to `/`.
- Listing: one `list_dir` per folder, cached for the step (failures aren't);
  a symlink gets one `stat` in the same job to tell a folder from a file;
  non-UTF-8 names show lossily and aren't choosable.
- Completion: a pause completes inline (untyped part selected; not after a
  deletion); Tab completes with the caret after it, and enters a folder the
  segment names alone; → enters the selected row or the named folder; ← and
  Backspace go up only on an empty segment with no selection (the field's
  actions are intercepted in the sheet's capture phase).
- `Workbench::is_empty` (`workbench_root.rs`): no root and no tabs.
- T553 F1: `link_changed` clears a shown error once the link dials again or
  connects, whoever asked; regression test
  `tests::remote_connect_folder::a_retry_elsewhere_clears_the_error`.
- `local_window` (no tabs, optional root) now lives in `tests/remote_connect.rs`,
  which its `another_window` uses, and `remote_connect_folder.rs` reuses.
- `remote.open` in the File menu after Open Folder: `crates/fe-keymap/tests/menu.rs`'s
  pinned File list follows it (scope added in rev 2).
- The sheet going on to Folder once connected: part 3's tests in
  `tests/remote_connect.rs` (`connecting_lines`, `two_sheets_share_a_link`) now
  assert the Folder step instead of the "Connected to neon" line; the footnote
  check moved to the Starting step (scope added in rev 2).
- Review round 1 (h3fbj8):
  - F4: the Folder rows are now kiln-ui's `List` (`FolderRows` delegate:
    folders selectable, files not) unchanged; the sheet moves its selection
    from the path field's keys (`set_selected`), enters on `ListEvent::Confirmed`,
    and hands focus back to the field from `on_focus_in` on the list, so no
    kiln change was needed. The Host step's completion list (part 3) still
    draws its own `uniform_list`, as its module docs say.
  - F2: listings out are kept per folder (`Folder::out`), each with its own
    slow-spinner flag, and a completion waiting for a listing names its
    folder; test `listings_out_are_asked_once_each`.
  - F3: Open keeps the field's bytes, trimming only trailing `/`s; test
    `open_keeps_a_trailing_space`.
  - F5: a deleting key's mark is dropped once the key is done if the field
    didn't change; test `a_delete_of_nothing_still_completes`.
  - F1 (in-place window) is the design point above: it needs a replace-root
    opener in `crates/fastedit/src/main.rs`, outside this card's scope.
- Review round 2 (3kh6t8): F6, Open from an empty window on a folder a window
  is already on now closes the empty window too (`open_from_sheet` keeps the
  activated window as the one that takes its place); test
  `open_on_an_open_folder_takes_the_empty_window_too`.
- F1 carried to T558: rev 3's C2 accepts Open from an empty window opening
  the remote window on the same link (one connect) and closing the empty
  one; reusing that window's own handle in place (a replace-root opener in
  `crates/fastedit/src/main.rs`) is T558. `open_uses_an_empty_window`
  already asserts C2 as respecced, so it is unchanged.
- Review rev 3 round 1 (7afd0r):
  - F2: leaving Folder (Back, Esc, Cancel) no longer cancels the link's dial:
    only leaving Connecting cancels its connect. A Folder link can be
    reconnecting for a remote window, and that reconnect goes on; a link no
    one else uses still closes. Test `leaving_folder_leaves_a_reconnect_to_its_window`,
    over part 3's `cancel_waiting`, `when` and `wait` (now `pub(super)` in
    `tests/remote_connect.rs`).
  - F3: completions and Folder navigation edit the field through its input
    handler (`replace_text_in_range`, one undo step) instead of `set_value`,
    so undo takes a completion back and the typing before it stays undoable;
    Tab over an inline completion only moves the selection. Undo and redo
    count as non-typing, so their pause only lists. The sheet's own edit is
    told from the user's typing by the value it set (`Folder::own`). Test
    `undo_takes_back_a_completion`.

