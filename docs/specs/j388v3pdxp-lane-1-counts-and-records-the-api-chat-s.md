---
task_uid: "01m7n3ae9ydxp3zvj388v3pdxp"
task: "T380"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Test in crates/fe-workbench/src/lane_record_tests.rs: a restart during a tool turn brings back a proposal not yet handed in as lane 1's pending work"
    required: true
    manual: false
  - id: "C2"
    text: "Test in crates/fe-workbench/src/lane_record_tests.rs: a refactor preview replacing a chat review with pending hunks and a new file keeps lane 1's pending count, and a restart brings both back once"
    required: true
    manual: false
---

# Lane 1 counts and records the API chat's own pending proposals (T361 F17)

# Lane 1 counts and records the API chat's own pending proposals

Follow-up of T361 (agent lanes card 7), its round-4 review finding F17 (high, filed here as it crosses T350/T620's code).

## The problem

The API chat's tool loop (T620, `agent_tools.rs`) keeps its pending proposals in `ChatProposals` (one per chat, held by `chat_tool_loop.rs`): before a turn hands its changeset in, and after the AI Changes panel gives a handed-in changeset back (`ChatProposals::returner`, kept in `ChatProposals::kept`). Lane 1's work (`LaneWork`, T350/card 6) never sees either: `Workbench::keep_shown_turn` returns early for a turn its chat asked back ("isn't kept in the lane's work"), and nothing tallies proposals not yet handed in. So that undecided work is missing from lane 1's pending count and conflicts, and from the lane record T361 writes (`Workbench::lane_record`), so a restart during a tool turn, or after a refactor preview replaced the chat's review, loses it.

## The fix

Give lane 1's tally and the lane record a view of the chat's live proposals and given-back changesets (an accessor on `ChatProposals` reached through the chat panel), counted and detached once each: a proposal both live and in the shown or a kept changeset is the same `Rc`, so dedupe by pointer, and a decided new file by the changeset's state. Restored work comes back as lane 1's detached work, as T361 restores it.

## Tests

- A restart during a tool turn with a proposal not yet handed in brings it back as lane 1's pending work.
- A refactor preview replacing a chat review with pending hunks and a new file keeps lane 1's pending count, and a restart then brings both back, nothing twice.

## Implementation notes

- `ChatProposals::lane_work` (agent_tools.rs) lists the chat's live undecided
  proposals that the shown lane-1 changeset doesn't hold, as `ChatWork`. It
  absorbs given-back changesets first. An existing file's proposal is
  deduped by `Rc::ptr_eq` against the shown changeset's proposal for that
  path. A new file is skipped when it belongs to the shown turn, and whether
  it's pending is re-read from its changeset (`refresh_new`: shown, else
  kept).
- Reached through the chat's tool loop, not by reading `ChatPanel` at tally
  time: Apply calls `adopt_proposal` → `sync_lanes` while the panel is being
  updated, and reading it there panics. `ToolLoop::attach` (which runs when
  the chat panel follows its workbench, and for each new chat) hands its
  `Rc<RefCell<ChatProposals>>` to the lane store as a `Weak`
  (`LaneStore::follow_chat`). The weak handle is kept across the store's
  reset when the root changes.
- `Workbench::chat_work` (lanes.rs) feeds that into `tally` for lane 1,
  after the shown turn (counts via the existing `proposal_counts`; a pending
  new file counts as one hunk, as `Changeset` counts it). It also feeds
  `lane_record`, via `detach_chat` (`PatchChange::detach` / `PatchChange::New`,
  as `detach_turn` does). Restored work comes back through T361's existing
  path as lane 1's detached work.
- `propose_edit` now calls `sync_lanes` after a proposal that didn't change
  the shown changeset, so a tool turn's proposals are counted and saved as
  they're made.
- Only undecided live proposals are counted. Decided ones stay in
  `ChatProposals` indefinitely, so settling them on every tally would
  re-mark the lane as settled after each turn start.
- Carried T366 F2: `LaneStore::from_snapshot` now starts from a store with
  no lanes, so no lane 1 made now can be taken for the snapshot's.
  Test: `lanes_tests::a_snapshot_whose_lane_1_started_now_keeps_its_sessions_and_work`.
- Carried T366 F1: `LaneStore::departed` notices the store went Local on the
  same root only because its own departing claim held it (A → B → A before
  the worker answered). It drops to Unclaimed after the snapshot is saved
  and the claim is given back, and `Workbench::took` then calls
  `claim_lanes`, which takes the lock and reads the record again. Test:
  `lane_record_tests::coming_back_to_a_root_before_the_worker_answered_owns_it_again`.
- Reused: `with_editors`/`Made`, `proposal_counts`, `PatchChange::detach`,
  `refresh_new`/`absorb`, and the existing lane_record_tests helpers
  (`setup`, `draw`, `store`, `close`, `open_root`, `restored`).
  `lane_record_tests::finish` is a small copy of `agent_tools_tests::run`
  (agent_tools_tests.rs:1322, generic over the output here). That file is
  outside this task's scope; the copy could move to a shared test helper.

### Round 2 (review of the first candidate)

- F1: `propose_edit` notifies the lane store after every successful
  proposal, so the record is written even when no count changed. Test:
  `a_proposal_revised_with_its_count_unchanged_is_recorded_as_revised`.
- F2: the lane store holds every chat's `ChatProposals` strongly
  (`LaneStore::chats`, the current one last). It lets go of a replaced chat
  only once nothing of it is left to decide or settle and the review shown
  isn't one of its turns (`Workbench::chat_work`, `ChatProposals::has_turn`).
  A new root's store starts with no chats (the shown turn isn't carried
  either). `ToolLoop::folder_changed` follows the chat again whenever its
  tools are under the workbench's root, `attach` included. Tests:
  `a_chat_replaced_while_its_review_shows_keeps_it_lane_1s_after_a_preview`
  and `a_chat_replaced_after_a_preview_took_its_review_keeps_it_lane_1s`.
- F3: `ChatProposals::lane_proposals` also walks the kept changesets'
  existing-file proposals, deduped by pointer against the live ones and the
  shown ones. `absorb` keeps a given-back changeset while one of its
  proposals is undecided, as recorded. Kept new-file entries aren't listed:
  the live new file is the authoritative one (a carried or replaced entry is
  a duplicate or superseded). Test:
  `a_stale_hunk_a_later_proposal_left_stays_lane_1s_conflict`.
- F4: `ChatProposals::settle_lane_work` reports decided work with accepted
  hunks that the shown review doesn't hold, each once. Existing proposals
  are tracked by `Weak` pointer and new files by (turn, path), in
  `Settled`. It also reports the accepted work of a given-back changeset
  that `absorb` lets go of. `tally` settles them for lane 1, so a fresh turn
  start still resets the settled flag and nothing is settled twice. Tests:
  `accepting_the_last_hunk_after_a_preview_took_the_review_settles_it`,
  `a_partly_accepted_proposal_rejected_after_a_preview_is_still_accepted`
  and `a_new_file_accepted_before_a_preview_took_its_review_is_written`.
- F5: `LaneStore::has_work` is also true while a chat holds undecided work
  (`ChatProposals::holds_lane_work`), so an edit recounts at once. Test:
  `a_user_edit_under_a_proposal_not_handed_in_counts_its_conflict_at_once`.
- F6 (follow-up): `lane_record_tests::finish` still copies
  `agent_tools_tests::run` (agent_tools_tests.rs:1322), which is out of
  scope. The test suites also hold eight `editor_of` copies
  (agent_tools_tests.rs:1369, agents_panel_tests.rs:546,
  chat_changeset_tests.rs:192, chat_apply_state_tests.rs:211,
  save_commands_tests.rs:56 and others) that belong in `crate::tests`. Here,
  lane_record_tests reuses `lanes_tests::editor_of` rather than adding a
  ninth copy.
- Reused: `lanes::proposal_counts` (made `pub(crate)`) for recorded counts
  in agent_tools.rs, and `lanes_tests::editor_of`.

### Round 3 (review of the second candidate)

- F2: a chat's ownership of a review no longer depends on its live
  proposals. `ChatProposals::handed` records each turn it handed in, and
  `has_turn` reads that set. So a replaced chat whose shown review's stale
  proposal lost its live entry (a no-op later proposal) is kept until the
  review comes back and its work is counted. `absorb` then keeps that
  changeset because its proposal is still undecided. Test:
  `a_replaced_chats_stale_review_its_file_no_longer_proposed_to_stays_lane_1s`.
- F4: `settle_lane_work` settles accepted new files from every kept
  changeset but the shown one, once each by (turn, path), whatever became of
  the live entry. Test:
  `a_new_file_accepted_then_proposed_to_again_is_written_once_its_review_is_given_back`.
- F7: when lane 1's turn starts with nothing pending, `Workbench::lane_turn`
  calls `ChatProposals::forget_settled` on every chat. It marks everything
  accepted so far (kept changesets, the shown one, and any let go of) as
  settled without reporting it. An older acceptance coming back later can no
  longer set the fresh turn's settled flag. Tests:
  `a_fresh_turn_rejected_after_an_accepted_review_kept_by_its_live_files_is_rejected`,
  `..._let_go_of_is_rejected` and `..._after_an_accepted_new_file_is_rejected`.
- F6 is still the documented follow-up (see round 2).
