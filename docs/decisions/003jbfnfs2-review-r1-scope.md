# T2055 review r1 (codex, 8jdm2k): what's fixed, and what needs scope

The gate passed on 70dabe781. The review asked for changes in 11 findings.
Commit 9d4eb3d8f fixes what the card's scope allows. The rest needs files
outside it. Each finding below names the files it needs and the fix
proposed, so the lead can widen the scope or move it to a follow-up card.

## Fixed in scope (9d4eb3d8f)

- **F1, Close Window.** The pill runs `window.close`, so it goes through the app's
  close handlers (`hot_exit.rs` `take_quits`), which ask about unsaved
  items. A window opened on a location that turns out to be a file is
  removed only while `close::window_items` is empty.
  - Tests: `tests::remote_window::close_remote_window_asks_about_unsaved_edits_first`
    and `tests::remote_window::a_window_opened_on_a_file_stays_if_a_tab_was_opened_in_it_meanwhile`.
- **F8, part.** A connection's log (ssh's stderr and the bootstrap's
  transcript) is kept when it disconnects or is lost, followed by how it
  ended.
  - Not fixed: the log while a connect runs. Connector's `Log` is private
    to `fe-remote-client/src/connect.rs` and comes out only in `Failed` or
    in the `Connection`. A live view needs connect.rs to hand out a log
    handle.
  - No test: a `Connection` with a non-empty log is built only by
    `Connector` over the fixture binary. `Connection::over` has an empty
    log.
- **F11, unknown progress.** Installing with no percentage draws the Runs panel's unknown
  progress line, reusing `runs_panel::progress_line`: the whole width at
  `UNKNOWN_PROGRESS_ALPHA`.
  - Test: `tests::remote_pill::installing_with_no_known_percentage_still_underlines_the_pill`.

## Needs scope

| Finding | Files needed | Proposed fix |
|---|---|---|
| **F2** high: Disconnect leaves the mux up while a watcher holds `Arc<Connection>` | `crates/fe-remote-proto/src/mux/mod.rs` (`hang_up` is private; `close` takes `self`) or `crates/fe-remote-client/src/remote/conn.rs` | A `Conn::shutdown()` / `Mux::hang_up(&self)` that `RemoteLink::disconnected` calls before `conn.disconnected()`. Test with a live watch. |
| **F3** high: Cancel doesn't stop ssh, prompts or the install | `crates/fe-remote-client/src/connect.rs` (`Connector::connect` takes no cancel signal; `Connect.cancelled` is internal), `fetch.rs` for the download | A cancel token in `Connector` that kills the spawned link and stops the download. `Dial` carries it. |
| **F4** high: local files open in a remote window, and bare-root routing | `start_page.rs` (89, 101), `workbench_files.rs` (96, Open File), `open.rs` (393); `ipc.rs` is in scope | Route local selections from a remote window to a local window, and match document routing by `ProjectLocation`. |
| **F5** high: no pill on Linux | `kiln/crates/kiln-shell/src/window_frame.rs` (`TopRow` doesn't draw `TitleBarItems`) | TopRow draws the items' left slot, or the pill goes in another Linux slot. |
| **F6** medium: `--wait` on a remote target returns at once | `crates/fastedit/src/wait.rs`; `ipc.rs`/`main.rs` are in scope | Host-qualified wait ids and remote-open completion. Or refuse `--wait` with a remote target until T2260 opens tabs through the host. |
| **F7** medium: NeedsSignIn never fires for real | `crates/fe-workbench/src/git_askpass.rs` (only builds a whole `Askpass`; fe-git's answer callback is private) | `git_askpass` exposes its answer fn, which `ssh_dial` passes as `Connector.sign_in.answer`, so the connector's own askpass reports `SigningIn`. Then the Prompting wrapper goes. |
| **F9** medium: opening `ssh://h/p` removes a real local `/p` recent | `crates/fe-workbench/src/workbench.rs` (759 records the root as a local recent) | Don't record a remote location's root as local, and drop `record_location`'s removal. |
| **F10** medium: the window title isn't `app — neon` | `workbench.rs` (794, 1312: `title_bar::name(root)`), `workbench_chrome.rs` (95) | Use `title_bar::location_name(self.location())`. Open question: the project ▾ widget. The design's "Title: app — neon" reads as the window's title, and the pill beside the widget already names the host. |

F2, F3 and F8's live log sit with reconnect and connection lifetime, so they may fit T1991. F4 and F6 sit with tab and file routing, so they may fit T2260.

## The lead's call (respec r6)

Rev 6 adds `window_frame.rs`, `workbench.rs`, `workbench_chrome.rs`,
`wait.rs` and `git_askpass.rs` to the scope.

**Fixed in this card, with tests**

- **F5, the pill on Linux.**
  - kiln-shell's `TopRow` draws a per-window leading item after the menu
    bar (`window_frame::set_top_row_leading`). `attach_remote` gives a
    remote window's pill there, drawn only while the window has no unified
    title bar.
  - `Shell` builds `TopRow` in `shell.rs`, which is out of scope, so the
    item is registered per window rather than passed through
    `Shell::set_title_bar_items`. Passing it through `Shell` would be the
    tidier home if `shell.rs` is ever in scope.
  - Test: `tests::remote_pill::without_a_unified_title_bar_the_menu_bars_row_has_the_pill`.
- **F6, `--wait` on a remote location.**
  - `cli::parse` refuses `--wait` with a remote target: `tenmoku: --wait
    can't wait on a remote location yet: <target>. Open it without
    --wait.`, exit 2, before any handoff or launch.
  - `wait::files_of` skips remote targets.
  - The message is `workbench-remote-wait` in fe-workbench's catalogue
    (`fe_workbench::remote_wait_refusal`), as `crates/fastedit/l10n` isn't
    in scope.
  - Test: `wait_on_a_remote_location_is_refused_saying_why` in `location_handoff`.
- **F7, NeedsSignIn on a real prompt.**
  - `git_askpass::prompter` gives an askpass's parts, and `Dial` carries
    them as a `SignIn`.
  - `ssh_dial` hands that to `Connector.sign_in`, so the connector's own
    askpass reports `SigningIn`. Its answer is wrapped by
    `remote_window::signing_in`: Needs sign-in while it waits, Connecting
    once it's answered, on every window on the host.
  - The Prompting transport is gone.
  - Tests: `a_connect_from_a_window_asks_for_sign_in_there` and
    `a_sign_in_prompt_reads_as_needs_sign_in_until_answered`.
- **F9, the stray local recent.** A remote window's root isn't recorded as a local recent
  (`workbench.rs`), and `record_location` no longer removes one.
  - Test: `opening_a_remote_folder_keeps_the_local_recent_at_its_path`.
- **F10, the title.** The window title, its updates and project ▾ read
  `title_bar::window_name`: `app — neon` for a remote location.
  - Test: `a_remote_window_is_titled_with_its_folder_and_host`.
  - The pill goldens show `demo — neon`.

**Moved out, already in those cards' specs**

- **T1991:** F2 (shut the transport on Disconnect), F3 (cancel a connect
  in progress) and the live connection log during a connect (F8's rest).
- **T2260:** F4 (local files and documents routed by `ProjectLocation`,
  away from remote windows).

## Review r2 (codex, a9zkbz)

The r2 review verdicts F1 and F5–F11 fixed, and withdraws F2–F4 per the
r6 call. Its three new mediums are all in scope and fixed:

- **F12, a kept provisional window's identity.**
  - A window opened on a location that turns out to be a file, and that
    is kept because something was opened or typed in it, is re-rooted at
    the file's folder. `Workbench::set_remote_root` moves its location,
    tree, layout key and recent. The file opens there, unless a window on
    a folder above it had it.
  - `re_root` now takes the location, so a remote re-root keeps its host.
  - Reopening the URI matches a window on a folder above the file, never
    one rooted at the file itself (`folder_window_above`).
  - Test: `a_window_opened_on_a_file_stays_if_a_tab_was_opened_in_it_meanwhile`,
    which now reopens the URI.
- **F13, a double open of one folder.** `open_remote` checks `window_on`
  again once the stat answers.
  - Test: `two_opens_of_one_folder_while_connected_open_one_window`, which
    fails without the recheck.
- **F14, the case probe.**
  - A root this machine shares (the same device and inode) is asked as
    `FileTree::open` asks (`local_ignores_case`). That keeps local trees,
    `/` among them, as they were.
  - Elsewhere the probe looks inside the root: the first entry with a
    letter, looked up with its case swapped.
  - Tests: `a_root_this_machine_shares_keeps_its_own_case_rule` (`/`) and
    `the_trees_case_rule_is_the_host_folders_own`, whose host root's parent
    isn't served at all.
  - A mount root whose case rule differs from its parent's isn't tested:
    making one takes privileges a test doesn't have.
