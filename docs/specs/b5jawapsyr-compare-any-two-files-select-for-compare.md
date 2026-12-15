---
task_uid: "01m8teaer507sc22b5jawapsyr"
task: "T2321"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests in tests::compare_files pass: Select for Compare on a.txt then Compare with Selected on b.txt opens a diff tab with a.txt read-only left and b.txt's buffer editable right showing the changed row; asking again shows the same tab; with both rows selected Compare Selected opens the same pair. Here 'both rows selected' means rows selected by click and cmd-click; which side a row takes after a shift-range selection is out of this card's scope and is follow-up T2509."
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests in tests::compare_files pass: the menu leaves the items out with no file remembered, with the remembered file deleted, with three files selected, and on a folder"
    required: true
    manual: false
  - id: "C3"
    text: "fastedit tests cli_diff_tests pass: --diff a b and -d a b parse to a diff of the two absolute paths; one path, three paths, a folder, a missing file and an ssh:// location are errors with their messages; --help lists --diff"
    required: true
    manual: false
  - id: "C4"
    text: "fastedit tests ipc_diff_tests pass (a request with diff round-trips the wire format; one without parses as before) and fastedit test diff_flag passes (TENMOKU_NO_IPC=1 tenmoku --diff missing b.txt exits 1 with the message and opens no window)"
    required: true
    manual: false
  - id: "C5"
    text: "command_catalog_tests and typed_command_ids_tests list the three project_panel commands; cargo nextest run -p fastedit --test user_docs_fresh passes; getting-started.md has a From the command line section listing --diff, --wait and --new-window"
    required: true
    manual: false
---

# Compare any two files: Select for Compare, Compare with Selected and Compare Selected in the project tree's menu, and tenmoku --diff <a> <b> (-d) over IPC with --wait, reusing diff.compare_file's view

# Compare any two files: from the project tree's menu and `tenmoku --diff a b`

User request (2026-12-02): "diff any two files (from the tree's context menu,
a command, CLI `tenmoku --diff a b`?), and two folders side by side reusing
the existing git diff view." This card does two files. The folders card
depends on it (it reuses the menu items and the flag).

## What's there (main @ 8b7bf59b5)

- `diff.compare_file`, "Compare Active File With…" (`git_diff.rs`
  `compare_file`, `compare_with`): picks another file (or takes `:diffsplit
  {file}`'s argument) and opens a `DiffView` with that file read-only on the
  left, path-less, highlighted in its own language (T797), and the active
  file's buffer editable on the right. `diff.compare_saved` (T363) compares
  a file with its saved text. Neither needs a repository.
- The project tree's right-click menu (`project_panel_menu.rs`, items are
  `project_panel.*` commands run through `ProjectPanel::run_op`) has no
  compare items. The tree has multi-select (T1752).
- `tenmoku` takes `--wait`, `--new-window`, `--perf` and paths
  (`crates/fastedit/src/cli.rs`). A running instance gets them over
  `ipc.rs` (`Request {targets, new_window, wait, cwd}`). There's no
  `--diff`; VS Code's is `code --diff <a> <b>` (`-d`).

## Change

### fe-workbench

- `Workbench::open_compare(left: PathBuf, right: PathBuf, window, cx)`, pub
  for the app. It opens the file compare `compare_with` already makes:
  `left` read-only, `right` as its open buffer or read from disk,
  editable, titled as `diff.compare_file`'s tab is. Asking again for the
  same pair shows the open tab. Make the one helper it needs `pub(crate)`.
  Change nothing else in `git_diff.rs`.
- Three tree commands, items in the file menu after Open to the Side's
  group, in a group of their own:
  - `project_panel.select_for_compare`, "Select for Compare": remembers
    the row's file (one at a time; a new one replaces it).
  - `project_panel.compare_with_selected`, "Compare with Selected": on a
    file other than the remembered one, opens `open_compare(remembered,
    this)`. Shown only while one is remembered and it still exists.
  - `project_panel.compare_selected`, "Compare Selected": shown when
    exactly two files are selected. Opens `open_compare(first selected,
    second selected)` in selection order.
  Items that would do nothing are left out, as the menu's module docs
  say. Folders don't get these items in this card (the folders card adds
  them).
- Strings in `l10n/en-US/project.ftl` and the titles in `commands.ftl`.

### The command line

- `tenmoku --diff <left> <right>` (also `-d`) opens the compare in the
  window whose root holds `right` (else the window a plain
  `tenmoku <right>` would use), over IPC when an instance runs. `--wait`
  waits until the diff tab closes. `--new-window` is honoured.
- Both must be existing local files. A missing path, a folder (until the
  folders card), an `ssh://` location or a count other than two exits 1
  with a one-line message on stderr (strings in
  `crates/fastedit/l10n/en-US/cli.ftl`). `--help` lists the flag.
- IPC: the request gains an optional `diff: [left, right]`. An older
  server ignores the unknown field and opens nothing new, so the client
  checks the reply. Say in `ipc.rs`'s module docs what a server too old
  for it does.

## Tests

- `crates/fe-workbench/src/tests/compare_files.rs` (declared in
  `src/tests/mod.rs`): with `a.txt` and `b.txt` in a folder, Select for
  Compare on `a.txt` then Compare with Selected on `b.txt` opens a diff
  tab, `a.txt` read-only on the left and `b.txt`'s buffer editable on the
  right, with the changed row shown. Asking again shows the same tab.
  Selecting both rows offers Compare Selected, which opens the same pair.
  The menu leaves the items out when they'd do nothing: no file
  remembered, the remembered file deleted, three files selected, a folder.
- `crates/fastedit/src/cli_diff_tests.rs` (declared from `cli.rs`): `--diff
  a b` and `-d a b` parse to a diff of the two absolute paths; one path,
  three, a folder, a missing file and `ssh://` are errors with their
  messages.
- `crates/fastedit/src/ipc_diff_tests.rs` (declared from `ipc.rs`): a
  request with `diff` round-trips through the wire format. A request
  without it parses as before.
- `crates/fastedit/tests/diff_flag.rs`: `TENMOKU_NO_IPC=1 tenmoku --diff
  missing b.txt` exits 1 with the message, and opens no window.

`command_catalog_tests.rs` and `typed_command_ids_tests.rs` list the
commands; `docs/user/src/reference/commands.md` is regenerated
(`cargo nextest run -p fastedit --test user_docs_fresh` passes);
`docs/user/src/getting-started.md` gets a short "From the command line"
section listing `--diff` beside `--wait` and `--new-window` (it has none
today).

## Implementation notes

- **Reused:** `git_diff.rs`'s `compare_with` (the diff `diff.compare_file`
  opens) and `relative` (its side titles), both made `pub(crate)`;
  `ProjectPanel::selection`, the tree's `find`/`row`, the menu's `kept`
  filter; `ipc::route_document` (via a `document_window` factored out of
  `open_target`, which both use) and `ipc::while_open`; `wait.rs`'s wait set.
- **Deviations in `git_diff.rs`:** besides making `compare_with`
  `pub(crate)`, it now returns a task of the `DiffView` it placed instead of
  detaching it (`compare_file` detaches it as before): `--wait` on a diff
  needs to know when the compare has landed or failed, and `open_compare`
  registers that view (review r2 F1). A new `show_landed` shows a compare
  asked for again while it's read under that ask's own landing guard, so
  the private `Landing`/`may_show` stay private (r2 F7). `read_file` refuses
  a FIFO, device or socket unread (a link to a file is the file), which
  guards the tree's commands and `diff.compare_file` alike (r2 F8).
- **`Workbench::open_compare`** lives in `lib.rs` (the only in-scope home on
  `Workbench`), with `has_compare` (pub, for `wait.rs`) and `compare_tab`.
  It records the view each compare opens with its two absolute paths (a
  `Compares` global of weak `DiffView`s), never by titles, so a root change
  before or after it lands doesn't lose it (review F1). A compare still
  reading its files is coalesced: a second ask for the pair shares the
  first's task, and shows its tab only if nothing newer was asked for,
  navigated to or opened meanwhile (F3, r2 F7). A remote window refuses with a toast and its
  tree's menu leaves the three items out (`ProjectPanel::offer_compare`, set
  by `follow_root`): the compare reads this machine's files (F2).
- **Select for Compare** remembers the file by its path from the tree's root;
  "still exists" is the tree still having a file row there (watcher-fed, no
  disk read on the main thread, and right in a remote window too). It's left
  out on the file it already remembers (it would do nothing). Compare Selected
  puts the file selected first on the left: the panel keeps the order rows
  joined the selection (`picked`): a row keeps its place as the primary
  moves, and leaves it when deselected (F4, r2 F4). Before a cmd-click or
  shift-click, `sync_picked` brings `picked` to the selection as it is,
  however it was made (a plain click on the row already shown, a right
  click): rows no longer selected go, and selected rows it lacks join after
  the rest in the list's order (r4 F4). C1 covers click and cmd-click.
- **Follow-up T2509 (r3 F4, out of scope by the lead's respec):** a
  shift-range records only the row clicked, not the rows between, which
  `selection_in_order` sorts first as unrecorded. Select a.txt, cmd-click
  c.txt, shift-click a.txt, cmd-click c.txt off: a.txt and b.txt are left,
  and Compare Selected puts b.txt on the left. r4's `sync_picked`, made for
  the click case, records b.txt before the deselection, so this case now
  gives a.txt on the left too, but no test covers it: T2509 owns that
  regression test and any further range rules (which rows of a range come
  first).
- **`--diff` takes regular files only** (or links to them): a FIFO, device or
  socket is refused unread with its own message (F5).
- **Routing a diff** (`ipc.rs` `route_diff`) chooses among local windows
  only (`document_window`'s `local_only`): a remote window rooted at the
  same path is the host's folder and refuses a compare, so a local one is
  opened instead (r4 F9). A plain file open routes as before.
- **IPC:** a new server answers a `diff` request `{"ok":true,"diff":true}`; a
  reply without `diff` (an older server, which opened nothing) makes the
  client run the compare in a process of its own (`Handed::Failed` →
  `Start::Alone`), as when no server answers. Documented in `ipc.rs`'s module
  docs.
- **Cold launch with `--diff`:** `Cli::plan` gives the right file's folder as
  the root and no files, and the launch restores no saved windows (as a file
  launch), then opens the compare in the first window.
- **Scope expansions** (mechanical, each forced by the change):
  - `l10n/en-US/git.ftl`: `workbench-git-diff-not-a-file`, `read_file`'s
    message for a special file (r2 F8).
  - `workbench_root.rs`: one arm for `PanelEvent::Compare` in `follow_root`'s
    exhaustive match, where the panel's events reach the workbench.
  - `tests/project_menu.rs`: its file-menu pin and arrow walk now include
    Select for Compare's group.
  - `tests/l10n.rs`: its `--help` pin gains `--diff`'s lines.
  - `ipc_tests.rs`, `wait_tests.rs`, `tests/instance_handoff.rs`,
    `tests/location_handoff.rs`, `tests/wait_close.rs`: `diff: None` in their
    `Request`/`Cli` literals.
- **Shared test helpers:** `tests/mod.rs` gains `click_row_with`, `row_center`,
  `right_click_at`, `right_click_row` and `choose_menu_item`;
  `compare_files.rs`, `tests/project_menu.rs` and
  `tests/project_open_to_side.rs` use them (their own copies removed), and
  `compare_files.rs` uses the shared `draw`. `cli_diff_tests.rs` uses
  `cli_tests.rs`'s `parse` (F6).
- Extra test: `ipc_diff_tests::a_diff_opens_its_compare_in_the_right_files_window`
  routes a diff request into the window on the right file's folder and checks
  asking twice leaves one tab.
