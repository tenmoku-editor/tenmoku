---
task_uid: "01m7chd7rwkkn1qxaa0jcfrphp"
task: "T362"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Test in crates/fe-workbench/src/lane_buffers_tests.rs: two lanes proposing on one unopened file share a `BufferId`, and accepting one stales the other"
    required: true
    manual: false
  - id: "C2"
    text: "Test in crates/fe-workbench/src/lane_buffers_tests.rs: accepting the last pending hunk of a background file opens it unfocused, dirty, in a tab, and hot exit then backs it up"
    required: true
    manual: false
  - id: "C3"
    text: "Test in crates/fe-workbench/src/lane_buffers_tests.rs: closing the last editor with hunks pending after discarding edits brings back the hunks over the discarded text stale and the rest pending"
    required: true
    manual: false
  - id: "C4"
    text: "Test in crates/fe-workbench/src/ai_changes_panel_tests.rs: `ai_changes_panel_tests.rs`'s reopen tests still pass (they follow the file, and don't assert a new buffer)"
    required: true
    manual: false
---

# One buffer per path for every lane: LaneBuffers with clean editorless buffers following disk, accept opens a tab first, closed files detach and restore their hunks (agent lanes card 8) (Mac T1803)

# One buffer per path for every lane: LaneBuffers with clean editorless buffers following disk, accept opens a tab first, closed files detach and restore their hunks (agent lanes card 8)

Source: `docs/designs/agent-lanes.md` § Card breakdown, card **8** (the agent lanes design, Mac T1567, on main as e553a094a). The design files no cards itself; this is its card 8. Read the sections it cites before starting (quoted below or named).

Linux-OK: nothing in the card needs macOS; it builds and tests on Linux.

## The card, verbatim from § Card breakdown

**Wave C, after 6 (all ∥ with each other unless a dependency says so):**

8. **One buffer per path for every lane.** Size **m**. Deps: 5, 6. ∥.
   Files: `crates/fe-workbench/src/lane_buffers.rs` (new: `LaneBuffers`,
   clean buffers with no editor following the disk; accepting on one opens
   its tab first; detaching a closed file's hunks and restoring them),
   `crates/fe-editor/src/changeset.rs` (`BufferSet::load`),
   `crates/fe-workbench/src/ai_changes_buffers.rs` (lends `LaneBuffers`
   buffers), `crates/fe-workbench/src/open.rs` (an editor opened on the path
   takes its buffer and every lane's proposals). Tests: two lanes proposing
   on one unopened file share a `BufferId`, and accepting one stales the
   other; accepting the last pending hunk of a background file opens it
   unfocused, dirty, in a tab, and hot exit then backs it up; closing the
   last editor with hunks pending after discarding edits brings back the
   hunks over the discarded text stale and the rest pending;
   `ai_changes_panel_tests.rs`'s reopen tests still pass (they follow the
   file, and don't assert a new buffer).

### The breakdown's preamble, verbatim

Ordered; each card is at most m (about 2k lines with tests). **∥** marks
cards that can run in parallel with the others in the same wave once their
dependencies have landed. Files are where the card's change is; tests sit
beside them in each crate's `*_tests.rs` convention. Wave C's cards each
register commands or a panel through `workbench.rs` and the command
catalog, so parallel lanes there should expect small rebase conflicts in
those lists, not in each other's files.

## The AI agents record (`docs/decisions/50t8wt9we2-ai-agents.md`, T1779, helium 629e37c1)

**AI agents dependency.** This card is one of the agent-lanes cards the AI agents record (`docs/decisions/50t8wt9we2-ai-agents.md`, T1779, § 10 › Needed first) lists before **AG11** (Mac T1792, the Claude Agent session host): cards 1, 3, 4, 5, 6, 7, 8 and 18. The record makes Claude Agent `LaneKind::External { host: "acp" }` with `Backing::Worktree`, made by the workbench when a Claude Agent chat starts (not through `lane.open`), agent `acp.claude-agent`, name "Claude Agent", its `sessions` holding the ACP session id.

## Design sections it cites, verbatim

### What a lane owns

Undecided work belongs to the lane, not to whatever shows it, so no panel,
tab or newer turn can drop it.

- **`LaneWork`**, one per lane in the `LaneStore`: every proposal the lane
  has made that still has undecided hunks, by file, each an
  `Rc<RefCell<ProposedChange>>` (the same one editors and changesets hold),
  whether in a turn's changeset or **loose** (Apply's, made outside one);
  every new file and deletion it proposes, with its precondition (§ New and
  deleted files); the detached hunks of files no buffer holds now
  (§ Detached hunks); and every turn's `AiChanges` whose changeset isn't
  resolved, in turn order. A proposal leaves `LaneWork` when its last hunk
  is decided; a turn's `AiChanges` when its changeset is resolved, except
  the newest, which stays for Revert Turn as today.
- **The AI Changes panel is a view of the newest turn**, as today: a lane's
  newer turn takes the panel, as a newer Review does now, and the earlier
  turn's `AiChanges` stays in `LaneWork`, its pending new files with it
  (text in its `Changeset`; a new file gets a buffer only when accepted,
  and a tab at once, as `land_ai_changes` does today), still pending and
  still counted.
- **One user buffer per path.** `LaneBuffers` (in the owner's `LaneStore`)
  maps each canonical real path (resolved as `chat_apply::locate` resolves
  a block's file) to the one `Buffer` every lane and every editor uses for
  it. A lane that needs a file that is open takes the editor's buffer; one
  that isn't open is read into a buffer kept there with no editor; an
  editor opened on the path later (`open.rs`) takes that buffer and every
  lane's proposals on it. So two lanes editing one unopened file propose
  against one `BufferId`, and accepting one's hunk stales the other's by
  the existing rule. A background lane never opens a tab (accepting, the
  user's act, does: below); today's Apply,
  which opens the file in the active pane, still does for lane 1.
- **An editorless buffer is always clean**, so no unsaved text ever lives
  where hot exit and the close prompt can't see it:
  - A buffer a lane reads with no editor is the file's text from disk, and
    follows disk changes as a clean open buffer does (`disk_sync.rs`), its
    hunks going stale by the usual rules.
  - **Accepting** a hunk, file or turn on a buffer with no editor first opens
    the file in a tab in the active pane, unfocused, so the dirty buffer has
    an editor from the moment it is dirty, and saving, hot exit and the
    close prompt work as today. Rejecting doesn't dirty, so opens nothing.
  - **The last editor closing** runs the close prompt as today. Then the
    lane's undecided hunks on the buffer are detached (saved as § Detached
    hunks says, with the buffer's text as their base) and the buffer goes as
    today. Opening the file again, or a lane needing it, restores them onto
    the text then (what the user saved, or the disk's if they discarded),
    so hunks over discarded edits come back stale.
  - Chat's block header still clears when its file's editor closes, as
    today; the lane keeps the hunks, and opening the file shows them again.
- **Nothing saved.** A pending hunk isn't in the buffer, so saving, the
  language server, auto-save, `git status` and commit never see it.

### Conflicts

- **One hunk, one place.** A stale hunk shows in its editor block as stale
  (today's drawing), counts in its lane's chip (`lane 2 · 1 conflict`), its
  file's row in the review panel and the Changes group, and Request changes
  sends it back to the agent with the user's text as the next instruction.
- **Two lanes, one text.** Both lanes' hunks are on the one buffer
  `LaneBuffers` gives, each with its own lane chip. Whichever is accepted
  first goes in; the other's old text is gone, so it goes `Stale` by the
  existing rule (an insertion of the other lane at that point is stale by
  the position rule). The hunk header says `also changed by lane 3` while
  both are pending, read from the editor's other proposals' ranges.
- **The agent's base moved.** For a worktree lane, every hunk is checked at
  projection time, not when the agent wrote it, so a lane started on an old
  base shows conflicts only where the user's text actually differs.

## Scope

- `crates/fe-workbench/src/lane_buffers.rs`
- `crates/fe-workbench/src/lane_buffers_tests.rs`: new test file, declared from `lane_buffers.rs` (beyond the card's file list).
- `crates/fe-editor/src/changeset.rs`
- `crates/fe-workbench/src/ai_changes_buffers.rs`
- `crates/fe-workbench/src/open.rs`
- `crates/fe-workbench/src/lanes.rs`: `LaneBuffers` lives in the owner's `LaneStore` (§ What a lane owns) (beyond the card's file list).
- `crates/fe-workbench/src/lib.rs`: declares the new module (beyond the card's file list).
- `crates/fe-workbench/l10n-allow.toml`: fe-workbench's literal lint is `all = true` (beyond the card's file list).

## Criteria

Each Tests item of the card, verbatim, as a criterion.

1. Test in `crates/fe-workbench/src/lane_buffers_tests.rs`: two lanes proposing on one unopened file share a `BufferId`, and accepting one stales the other
2. Test in `crates/fe-workbench/src/lane_buffers_tests.rs`: accepting the last pending hunk of a background file opens it unfocused, dirty, in a tab, and hot exit then backs it up
3. Test in `crates/fe-workbench/src/lane_buffers_tests.rs`: closing the last editor with hunks pending after discarding edits brings back the hunks over the discarded text stale and the rest pending
4. Test in `crates/fe-workbench/src/ai_changes_panel_tests.rs`: `ai_changes_panel_tests.rs`'s reopen tests still pass (they follow the file, and don't assert a new buffer)

## Notes

- `BufferSet` is implemented by `ai_changes_buffers.rs`, `refactor_preview.rs` and two sets in `crates/fe-editor/tests/changeset.rs`: give `BufferSet::load` a default body (as `create` and `remove` have) so the others compile unedited.
- Editorless buffers follow disk as a clean open buffer does (`disk_sync.rs`).
- Ready task T1606 (Move to New Window) also touches `open.rs`.

## Implementation notes

- **`LaneBuffers`** (`lane_buffers.rs`) lives in every `LaneStore` as an `Rc<RefCell<…>>`, shared with changesets through `Made::lending`. It holds an `EditorModel` per file key (`open::file_identity`, as `chat_apply::locate` resolves). That model is either the file read with `loader::read` and no editor, or a split of the buffer of an editor that a lane's work is on. The editors counted here are tabs and the working sides of diff views (`git_diff`'s `file_editors`). `Workbench::lane_buffer`, `lane_propose` and `decide_lane_hunk` are the API that later cards (19, 20) call. Lane 1's Apply and Review still open tabs as before.
- **Lending.** `with_editors` lends the held buffers no editor shows next to the editors' guards. `BufferSet::load` returns a file's one buffer: an editor's, a held one, or a fresh read that the lanes then hold. `Changeset::follow` uses it, and `Changeset::buffers` and `Changeset::proposals` list a turn's buffers.
- **Opening.** `Pane::peer_model` asks, in order, for a peer tab, then a diff source, then `open::lane_model`. `git_diff`'s `file_model` asks for a tab, then `Workbench::lane_model`, then a diff source. Either way, an editor or a diff opened on a held file takes that buffer, whichever opens first. Taking the model doesn't mark the buffer shown; it counts as shown only once the lanes see an editor of it, so an SVG opened in its image viewer stays editorless. Each window's store is registered in `lane_buffers::init`. A deferred `observe_new` and `on_release` on `EditorView` handle the rest. Every new view, splits and other panes included, gets every lane's proposals on its buffer: loose ones, those of kept turns, and the shown turn's if it's a lane's. When the last editor closes, the hunks detach.
- **Accepting and reverting.** `decide_lane_hunk`, and Accept File and Accept All in the AI Changes panel (`Workbench::open_lane_tabs_to_accept`, called from `decide_ai_file` and `run_ai_changes_op`), first open an unfocused tab for every editorless held buffer with a pending hunk to accept. Revert Turn does the same for every file with an accepted hunk before it edits anything (`Workbench::open_lane_tabs`, F16). A diff view's working side doesn't count as a tab here: hot exit and the layout don't keep it, so a decision on a file only a diff shows opens its tab too (`Workbench::lane_tab`, F21). An accept made in a diff's working side itself (its hunk button, or a proposal command) opens the file's tab, unfocused, as the lanes follow its proposal event, before anything backs it up (`follow_lane_editors`).
- **Closing.** When the last editor closes, the buffer's hunks are detached, using the buffer's text as base:
  - Every kind of proposal keeps the same record, `fe_editor::DetachedHunks`: every hunk with its status, and the buffer's text then as the base of their ranges.
  - Proposals made outside a turn keep theirs on their `Loose` entry, with the entry's path set to the file's key, if a hunk is still undecided (F19).
  - The API chat's proposals not handed in yet keep theirs in `LaneStore::chat_detached`. The chat's reviews given back (`ChatProposals::returned_mut`) detach their files as a kept turn does. Both are counted in `referenced` and renamed through `ChatProposals::rename_buffer` (F18). Only the reviews given back are shown in new views (`proposals_on`). A proposal not handed in isn't, as the chat never showed one: nothing would keep the checkpoint of its accepts for Revert Turn until a changeset takes it (F22). One handed in while detached passes its record to the changeset that took it (`LaneStore::hand_over_chat_detached`, `Changeset::adopt_detached`), so it still comes back with its file.
  - Kept turns, and the shown turn if it's a lane's, keep every hunk of the file, decided or not, with its status, in the changeset (`Changeset::detach`, by changeset path). That record is authoritative when the file comes back. The changeset's memo of earlier statuses is not used for a detached file, so a hunk rejected or gone stale after the turn was set aside stays rejected or stale (F15).
  - All of them are written to the record as their undecided hunks (`PatchChange::from_hunks`: `turn_detached`, the loose entries, and `LaneStore::chat_detached_files`) and counted.
  - Restoring happens on any lane sync that finds a held buffer of the file: a reopened tab, a lane needing the file, or a record landing while the file is open or held.
  - Turns come back first (`LaneStore::restore_detached_turns`, the chat's returned reviews with them, then the shown turn), and then the loose, the chat's and the recorded proposals (`LaneStore::restore_detached`).
  - A loose or chat proposal is rebuilt inside the same `Rc` with `DetachedHunks::restore`. One restored from the record still goes through `PatchChange::restore`.
  - A turn's file goes through `lanes::follow_turn_file`: `Changeset::reattach` if it was detached, else `Changeset::rebind` (C4's reopen tests, and the chat's turns). `DetachedHunks::restore` and `reattach` place every recorded hunk with the placement rule (`lane_project::Placement`). An accepted hunk stays accepted wherever it's placed, whatever its text became, even an accept whose text was edited or discarded (F2). A pending hunk whose old text is in place stays pending, and a rejected hunk stays rejected. Anything else is stale for good.
  - Nothing edits the buffer to restore. `changeset::remake` (shared by `reattach`, `rebind` and `DetachedHunks::restore`) builds the proposal with `fe_buffer::ProposedChange::from_restored`, a new constructor that lands accepted hunks in place without an edit. So no other proposal on the buffer moves, whatever order things come back in (F14). The proposal is rebuilt inside the same `Rc`. The checkpoint keeps the accepts for Revert Turn, which asks first unless the text is the accepts' as they landed.
  - Hunks over discarded edits therefore come back stale for every kind of proposal.
  - Files are matched by key, whatever their name, so a symlink adopted by another name still restores.
  - Lane proposals attach when an editor is made, when a lane proposes, or when hunks are restored; not on every sync. A proposal an editor dropped stays dropped (`chat_apply_tests`).
- **Rename / Save As.** Each held entry remembers its model's path. When the editor gives the buffer another path, the entry is rekeyed to the new file and its loose proposals take the new key (`LaneStore::rename_buffer`). Kept turns and the shown turn rename their file to the editor's new path (`Changeset::rename_buffer`, which also renames the file's armed checkpoint, memo and detached record), so the file detaches and comes back under its new name, and the old name is another file (F3). A Save As onto a file the lanes have work on (a buffer they hold, detached hunks of it, or a new file a turn or the chat proposes there still pending: `Changeset::pending_new_files`, `ChatProposals::pending_new_files`) is refused before anything moves, with the prompt shown for a file open in another tab (`Workbench::lanes_use_file`, called from `workbench_files.rs`'s `uses_file`), so no turn's file is renamed onto another's. That prompt's wording ("open in another tab") is the one there is; a lane-specific one would need an l10n string, a follow-up.
- **Disk.** `disk_sync.rs` checks held editorless buffers alongside the editors' buffers: watcher batches through its canonical `matching` (a lane key is already canonical), rescans, and window activation. They run through the same per-buffer pipeline: one check at a time, every step checked against the stamp the check started with, and retried. A check that lands after an editor took the buffer goes on in that editor, so a dirty buffer still asks; so does a watcher match that lands after it, as each matched lane buffer is resolved to whoever holds it then (`Workbench::holder`, F9). A reload of an editorless buffer lists the AI Changes panel's turn again, as an editor's edit does, and so does restoring the shown turn onto a buffer (`list_ai_changes`, now `pub(crate)`), so the panel's counts follow with no editor open (F23). The pipeline now runs on a `Holder` (an editor, or the lanes' model of a buffer) instead of an editor.
- **Opening.** Every route that makes an editor of a file takes the lanes' buffer: `Pane::peer_model` for opens, `open_as_text` and now a large file's viewer made an editor (`Pane::converted`), and `agent_tools::add_tab` for the chat's tools (F17).
- **Beyond the scope list** (seams, or reuse):
  - `workbench_files.rs`: `uses_file` asks `lanes_use_file` (F3).
  - `agent_tools_tests.rs`: `a_stale_hunk_undone_and_closed_reads_as_no_longer_applying` drops its editor handle before closing the tab, as the app does; while the test held it, the lanes kept the buffer, and the chat's tab (now taking the lanes' buffer) reopened on it.
  - `disk_sync.rs`: `Holder` and `Watched`, so editorless lane buffers go through the existing check pipeline (F5, F9, F10, F11) instead of a copy of it. Its `tests` module and `disk_sync_tests::rewrite` are `pub(crate)` for the lane tests.
  - `ai_changes_panel.rs`: `list_ai_changes` follows a reopened file through `follow_turn_file`. Accept File and Accept All open background files first. `ai_editors` is now `Workbench::file_editors`, so the panel lends, lists, arms and adopts accepts on diff views' working sides too (F4).
  - `lanes.rs`: every lane path that lends buffers or follows editors (`sync_lanes`, `lane_turn`, `lane_record`, `drop_lane_turn`, `reject_lane_work`, `review_lane`) uses `file_editors`. `follow_lane_editors` also observes a diff working side's edits, as `Workbench::editor_changed` does for tabs, so text edited there counts the lanes again (F4).
  - `lane_record.rs`: `PatchChange::from_hunks`, which `PatchChange::detach` now calls.
  - `open.rs` / `save_as_tests.rs`: `save_as_tests` and its `save_as` helper are `pub(crate)`, for the Save As test.
  - `crates/fe-editor/tests/changeset.rs`: tests for `detach`, `reattach` and `rename_buffer`.
  - `git_diff.rs`: `file_model` asks `Workbench::lane_model`. `git_diff_tests` and its `fixture`, `window`, `open_head_diff`, `diff` and `sides` are `pub(crate)`, and `workbench.rs` makes the `git_diff` module `pub(crate)`, all for the diff test.
  - `pane.rs`: `peer_model` takes the window and asks `open::lane_model` after diff sources. It is the only place an opening editor picks its model.
  - `workbench.rs` and `hot_exit.rs` make `hot_exit` and its `tests` module `pub(crate)`. `hot_exit_tests.rs` makes `project`, `init`, `launch`, `draw`, `run`, `wait` and `backups` `pub(crate)`, and gains `open_path`, which its `open_file` now calls. The lane tests use these instead of copying them.
  - `lane_record.rs`: the `dead_code` allow on `PatchChange::restore` is dropped, since it is now called.
  - `lanes_tests.rs`: tests for the carried findings.
  - `agent_tools_tests.rs`: `a_stale_hunk_undone_and_closed_reads_as_no_longer_applying` asserted that the chat's stale hunk stays on its closed buffer. The lane now keeps it and it comes back stale on the file read again ("opening the file shows them again"), so the assertion checks it's stale and not pending on the new buffer. The read's "no longer apply" text is unchanged.
- **Carried findings.** T356 F3 is fixed: the toast counts files with pending or stale hunks, tested by `lanes_tests::a_file_with_only_stale_hunks_counts_as_one_to_review`. T356 F2 is not fixed. Removing the chat-lane exclusion toasts on every chat Apply and Review, and that broke 17 chat suites (`chat_apply_state_tests`, `chat_changeset_tests`, `chat_panel_tests::apply`) that assert exactly which toasts show. Card 6 requires those suites to pass unedited, so F2 conflicts with that rule and is left to the lead to decide.
- **Rebased onto main's lane 1 Review** (T2236's follow-ups, which follow a closed file on their own). Its `reach_file` now follows a turn's file through `follow_turn_file` instead of `Changeset::rebind`, so a detached file comes back as recorded. Its `reach_loose` makes a loose proposal again from the hunks detached as the file closed when there are any, else from `Loose::saved` as before. `review_targets` lends buffers through `file_editors`. `agents_panel_tests::review_passes_over_work_it_cant_show` (beyond the scope list) expected Review to pass over a kept turn's file whose text changed while it was closed. With this card that turn's hunk comes back on the reopened file, stale over the other text, and Review shows it there to reject. So the test now checks that first, then removes the file and goes on as before.
- **Round 2 findings.** F2, F14, F15, F3 and F4 are fixed, each with a regression test in `lane_buffers_tests.rs` that fails on the round 2 code: `a_partly_accepted_turn_reopened_over_other_text_keeps_its_accepts_for_revert` (F2), `a_partly_accepted_turn_reopened_leaves_another_lanes_proposal_pending` (F14), `a_set_aside_turns_rejection_and_staleness_survive_a_close` (F15), `turns_follow_a_rename_and_a_save_as_past_a_close` (F3), and `a_turn_on_a_file_only_a_diff_shows_is_decided_and_reverted_there` (F4). `Changeset::restore` from round 1 is gone, replaced by `reattach`. F9 was ruled a follow-up then; with `disk_sync.rs` in rev 3's scope it's fixed here instead.
- **Rev 3 findings.** Each has a regression test that fails on the code before it:
  - F2: `an_accept_edited_before_a_close_is_still_the_turns_to_revert`, and `a_detached_file_over_discarded_text_keeps_its_decisions_for_revert` in fe-editor.
  - F14: `a_kept_turn_on_text_the_shown_turn_accepted_stays_pending_past_a_close`.
  - F3: `save_as_over_another_file_a_turn_proposed_to_is_refused`.
  - F16: `revert_turn_on_a_file_only_the_lanes_hold_opens_its_tab_first`.
  - F17: `a_large_files_viewer_made_an_editor_takes_the_lanes_buffer`, and `agent_tools::tests::the_chat_proposing_on_a_file_a_background_lane_holds_shares_its_buffer`.
  - F18: `agent_tools::tests::a_tool_turns_proposal_closed_and_reopened_comes_back_and_is_recorded` and `a_review_given_back_closed_and_reopened_comes_back_decided`.
  - F19: `a_loose_proposal_partly_accepted_keeps_its_accept_past_a_close`.
  - F9: `opening_a_held_file_while_its_watcher_match_runs_shows_the_disks_text`.
  - F20: `lanes_tests` uses `crate::tests::toasts`.
- **Rev 3, second review.** Each has a regression test that fails on the code before it:
  - F3, a pending new file: `save_as_over_a_new_file_a_turn_proposes_is_refused`.
  - F18, a hand-in while detached: `agent_tools::tests::a_proposal_detached_then_handed_in_while_its_file_is_gone_comes_back`.
  - F21: `accepting_and_reverting_on_a_file_only_a_diff_shows_open_its_tab_first`, with hot-exit backups. `git_diff_tests::git` is `pub(crate)` for it.
  - F22: `a_tool_turns_proposal_closed_and_reopened_comes_back_and_is_recorded` now checks that the reopened tool-turn proposal isn't shown to decide, and that once handed in, Revert Turn has its accept.
  - F23: `the_panel_lists_a_background_files_hunks_as_the_disk_and_a_restore_leave_them`, through `AiChangesPanel::listed` (test only).
- **Rev 3, third review.** F21, an accept in a diff's working side: `accepting_in_a_diffs_working_side_opens_the_files_tab`, for a lane's proposal made outside a turn and a turn's, with hot-exit backups. `a_turn_on_a_file_only_a_diff_shows_is_decided_and_reverted_there` checks the tab too.
  - fe-buffer's `from_restored` has its own tests in `crates/fe-buffer/tests/proposed_change.rs`, and `ProposedChange::from_detached` now calls it.
- **Reused:** `disk_sync`'s check pipeline and `matching`, `PatchChange::detach`/`restore`, `EditorModel::split`/`reload`, `Pane::add`, `EditorView::accept_hunk`/`set_proposals`, `loader::read`, `open::file_identity`, `Changeset::rebind` (its rebuild now shared with `reattach`), `lane_project::Placement`, `ProposedChange::from_detached` (now over `from_restored`), `Workbench::uses_file`'s refusal, `crate::tests::toasts`, and the hot-exit, Save As, disk-sync and git-diff test helpers.
