---
task_uid: "01m7b0hbn9sae1qdqsvevz48sj"
task: "T1812"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Test in crates/fe-workbench/src/lane_worktree_tests.rs: a rejected hunk not resurrected by the next revision or a restart"
    required: true
    manual: false
  - id: "C2"
    text: "Test in crates/fe-workbench/src/lane_worktree_tests.rs: an accepted hunk not turned into a conflict"
    required: true
    manual: false
  - id: "C3"
    text: "Test in crates/fe-editor/tests/changeset_whole_file.rs: add/add, delete/modify and already-deleted outcomes"
    required: true
    manual: false
  - id: "C4"
    text: "Test in crates/fe-workbench/src/lane_worktree_tests.rs: refs made under the root's layout key and only those cleared"
    required: true
    manual: false
  - id: "C5"
    text: "Test in crates/fe-workbench/src/lane_worktree_tests.rs: (own, from the AI agents record § 10, § 3 and § 8) a turn end signalled by an External worktree lane's host, as an ACP `session/prompt` response will be (AG11, T1792), freezes a revision and projects `r\u003ck-1\u003e`→`r\u003ck\u003e` into a turn `Changeset` set through `set_changeset`"
    required: true
    manual: false
---

# Worktree lane revisions and the decision ledger: make and clear a lane worktree, freeze revisions, project each against the one before, rebuild with decisions applied, whole-file preconditions for every lane (agent lanes card 18)

# Worktree lane revisions and the decision ledger: make and clear a lane worktree, freeze revisions, project each against the one before, rebuild with decisions applied, whole-file preconditions for every lane (agent lanes card 18)

Source: `docs/designs/agent-lanes.md` § Card breakdown, card **18** (the agent lanes design, Mac T1567, on main as e553a094a). The design files no cards itself; this is its card 18. Read the sections it cites before starting (quoted below or named).

Linux-OK: nothing in the card needs macOS; it builds and tests on Linux.

## The card, verbatim from § Card breakdown

**Wave D:**

18. **Worktree lane revisions and the ledger.** Size **m**. Deps: 4, 5, 7,
    8. Files: `crates/fe-workbench/src/lane_worktree.rs` (new: make and
    clear a lane's worktree as owner; freeze revisions; project
    `r<k-1>`→`r<k>`; `<lane>.ledger.json`; rebuild with decisions applied),
    `crates/fe-editor/src/changeset.rs` (`Kind::Deleted`, and the new-file
    and deletion preconditions for every lane), `crates/fe-workbench/src/lanes.rs`
    (`Backing::Worktree`; the tree-id check that starts the next turn).
    Tests: a rejected hunk not resurrected by the next revision or a
    restart; an accepted hunk not turned into a conflict; add/add,
    delete/modify and already-deleted outcomes; refs made under the root's
    layout key and only those cleared.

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

The record changes this card. § 10: card 18 "adds 'an ACP prompt response' to the turn ends that freeze a revision"; § 3: "At the end of each turn (the `session/prompt` response) the lane freezes a revision. It projects the revision's diff onto the user's buffers as `ProposedChange`s under `Origin::Ai { agent: "acp.claude-agent", session: <ACP session id> }`, with agent-lanes' `lane_project`. They go into a turn `Changeset` that the AI Changes panel shows (§ 8)." § 8: "At each turn end, the lane's frozen revision is projected into a `Changeset` (agent-lanes card 18) and set the same way" (`set_changeset`). So this card exposes freezing on a turn end as a `LaneStore` call an External worktree lane's host makes (AG11 makes it at the prompt response), not only the terminal's exit and Review lane. Helium's AG14 edit (29ba582f, T624) already adds "an ACP prompt response" to § Worktree lanes › Revisions' turn ends. Following the record; the last criterion is mine, from it.

Not in the record but needed by it: AG11 runs "Update lane before a prompt" and the record's worktree "starts from the user's saved tree ... frozen as an imported revision (agent-lanes' Update lane)". Update lane (`agent.update_lane`) is card 19's, which the record lists as "done without". This card does not take it on; where Update lane lands for AG11 is an open call for the lead, outside this card.

## Design sections it cites, verbatim

### Worktree lanes: a git worktree, frozen into revisions

For an agent that must run its own code. `agent.new_terminal` (or, later,
an external agent asking for `backing: worktree`) has the owner run
`git worktree add --detach <state_dir>/lanes/<key>/<n> <HEAD>` and starts
the agent there: a terminal's shell cwd, a task's process cwd. The agent
writes files there freely; review never reads the live worktree.

- **Revisions.** Review works on a **frozen revision**: a commit of the
  worktree's whole state (tracked and untracked, through a temporary index)
  on a private ref, `refs/tenmoku/lanes/<layout_key(root)>/<n>/r<k>`.
  Refs are shared by every linked worktree of a repository, and two roots
  (the main checkout and a linked worktree, say) can each own a lane 2, so
  the root's persistent layout key is part of every ref, and clearing a
  lane deletes only refs under its own root's key and number. A revision is
  frozen when a turn ends: the user's **Review lane**
  (`agent.review_lane`), the terminal's process exiting, a task ending, and
  once on restore. Between revisions the worktree's live diff feeds the
  Agents panel's `changed since review` count, and starts the next turn
  (§ Lifecycle).
- **Each revision is reviewed against the one before.** Review of `r<k>`
  projects the diff `r<k-1>`→`r<k>` (`r0` is `base`) onto the user's
  buffers with `lane_project(prev_text, rev_text, current, origin)`, so a
  hunk the user already accepted or rejected is not in the next diff and
  never comes back, and an accepted hunk is already in `current`, where the
  mapping places the next revision's hunks around it.
- **The decision ledger**, `<lane>.ledger.json`, records per revision and
  file each hunk's revision ranges and texts and its decision. Rebuilding a
  revision's projection (after a restart, or a buffer dropped) applies the
  ledger, so decided hunks stay decided; a revision whose hunks are all
  decided is done, and the next is reviewed against it.
- **Rejected work stays in the worktree**, where the agent's later work may
  build on it. Rejecting sends it to the agent as an instruction (Request
  changes); the next revision's diff shows only what changed since.
- **Update lane** (`agent.update_lane`) brings the user's tree into the
  worktree. It runs only when the lane's newest revision is fully decided
  and the worktree has nothing since it (else it is refused, saying why);
  it merges the user's saved tree into the worktree and freezes the result
  as an **imported** revision, which is never reviewed: it becomes the base
  of the next revision's diff, so the user's own changes never show as the
  agent's.
- **The user's tree** is never written by the agent. Accepting writes the
  user's buffers (dirty, unsaved), as an overlay accept does.
- **Cost.** A worktree per lane shares the object store but has its own
  checkout and its own `target/`. Lanes are worktrees only when they run
  code; open question 4 asks for a cap.

### New and deleted files

A whole-file change has no hunk to go stale, so each carries a precondition
checked when it is proposed and again when it is accepted.

- **New file**: the path must not exist, on disk or as a buffer. If it does
  at accept (the user made it meanwhile: add/add), the change is stale; the
  lane diff shows the user's file beside the lane's, and the user can copy
  from it. `Changeset::add_new_file` gains this check for every lane; today
  accepting over a path the user has since made makes a second buffer.
- **Deleted file**: the user's current text must equal the text the
  deletion was made against (the revision before, for a worktree lane). If
  the user edited it (delete/modify), the deletion is stale. If the user
  already deleted it, accepting changes nothing (the `AcceptedNoChange` of a
  hunk) and the deletion is decided.
- **Renames** are a deletion and a new file, each with its precondition.

### Lifecycle

```rust
pub enum LaneState {
    Working,        // the agent is producing; it may already have pending hunks
    PendingReview,  // its turn is over and it has undecided hunks
    Accepted,       // every hunk decided, at least one accepted
    Rejected,       // every hunk decided, none accepted
    Abandoned,      // ended (closed, disconnected, exited) with hunks undecided
}
```

A lane's **pending hunks** are every undecided hunk it owns, wherever it is
shown or not (§ Isolation › What a lane owns): `Pending` hunks, and `Stale`
ones until the user rejects them (`ProposedChange::reject` takes a stale
hunk). A turn's **end** is the agent's signal for an external lane
(`lane.finish`), the reply finishing, failing or being stopped for the chat,
and a frozen revision for a worktree lane (§ Isolation › Worktree lanes),
whose next turn starts when its worktree changes again; a terminal still
running with nothing written leaves the lane as it is.

| From | To | On |
| --- | --- | --- |
| (new) | Working | `lane.open`, New agent terminal, the chat's first send |
| Working | PendingReview | The turn ends with pending hunks |
| Working | Accepted / Rejected | The turn ends with none pending (Rejected also when it made nothing) |
| PendingReview | Working | Request changes or a review comment sent as the next instruction; the chat's next send; the agent starting a turn by itself |
| PendingReview | Accepted / Rejected | The last pending hunk decided |
| Accepted / Rejected | PendingReview | Hunks added outside a turn: Apply or Review Changes on a finished reply, a worktree lane frozen again |
| Accepted / Rejected | Working | A persistent lane (the chat) or a reconnected agent starts another turn |
| PendingReview / Accepted / Rejected | Working | A worktree lane's live tree no longer equals its newest revision's: the agent wrote again (checked on the worktree watcher's debounced events, by tree id) |
| Working / PendingReview | Abandoned | Closed by the user, the agent disconnects, or its terminal exits, with hunks pending |
| Working / PendingReview | Accepted / Rejected | The same, with none pending |
| Abandoned | Accepted / Rejected | Its last pending hunk decided: an ended lane's hunks stay decidable |
| Abandoned | Working | The same agent reopens the same session (`lane.open` with it) before the lane is cleared |

- **Restart.** A restored lane is reconciled before anything reads it:
  lane 1 is PendingReview with pending hunks, else Accepted or Rejected; an
  external lane restored as Working or PendingReview is Abandoned (its agent
  is gone) until `lane.open` reopens its session; a worktree lane's terminal
  isn't restored, so it is frozen once (its worktree is still there) and
  goes to PendingReview or stays as decided.
- **Closing.** An Accepted, Rejected or Abandoned lane stays listed in the
  Agents panel, dimmed, until the user clears it; clearing an Abandoned
  lane with hunks pending asks first and rejects them. Clearing removes its
  worktree (if any) but not its number from the record. Lane 1 never closes.
- **Counts.** "Agents working" in the title bar counts lanes in `Working`;
  the rail's count is lanes with pending hunks (PendingReview, and Abandoned
  ones not yet decided) plus those `Working`.
- **Tests.** Card 1 tests every row of this table headlessly, with the
  pending count and the worktree's tree id as inputs; card 6 tests lane 1's
  rows through the chat; card 19 tests a terminal lane through review,
  decisions and the agent writing again (Working, PendingReview, Accepted,
  Working, PendingReview).

## Scope

- `crates/fe-workbench/src/lane_worktree.rs`
- `crates/fe-workbench/src/lane_worktree_tests.rs`: new test file, declared from `lane_worktree.rs` (beyond the card's file list).
- `crates/fe-editor/src/changeset.rs`
- `crates/fe-editor/tests/changeset_whole_file.rs`: new test file for `Kind::Deleted` and the preconditions, fe-editor's `tests/` convention (beyond the card's file list).
- `crates/fe-workbench/src/lanes.rs`
- `crates/fe-workbench/src/lane_record.rs`: a worktree lane's revision refs go in `lanes.json` and its ledger beside it (§ Where the state lives) (beyond the card's file list).
- `crates/fe-workbench/src/ai_changes_buffers.rs`: the new-file precondition asks whether a path is open as a buffer, through the workbench's `BufferSet` (beyond the card's file list).
- `crates/fe-workbench/src/lib.rs`: declares the new module (beyond the card's file list).
- `crates/fe-editor/l10n-allow.toml`: fe-editor's literal lint is `all = true` (beyond the card's file list).
- `crates/fe-workbench/l10n-allow.toml`: fe-workbench's literal lint is `all = true` (ref and file name literals) (beyond the card's file list).

## Criteria

Each Tests item of the card, verbatim, as a criterion; items marked "(own)" are mine where the design gives none.

1. Test in `crates/fe-workbench/src/lane_worktree_tests.rs`: a rejected hunk not resurrected by the next revision or a restart
2. Test in `crates/fe-workbench/src/lane_worktree_tests.rs`: an accepted hunk not turned into a conflict
3. Test in `crates/fe-editor/tests/changeset_whole_file.rs`: add/add, delete/modify and already-deleted outcomes
4. Test in `crates/fe-workbench/src/lane_worktree_tests.rs`: refs made under the root's layout key and only those cleared
5. Test in `crates/fe-workbench/src/lane_worktree_tests.rs`: (own, from the AI agents record § 10, § 3 and § 8) a turn end signalled by an External worktree lane's host, as an ACP `session/prompt` response will be (AG11, T1792), freezes a revision and projects `r<k-1>`→`r<k>` into a turn `Changeset` set through `set_changeset`

## Notes

- "Make and clear a lane's worktree as owner" uses card 4's fe-git calls; refs are `refs/tenmoku/lanes/<layout_key(root)>/<n>/r<k>`.
- Untrusted folders refuse worktree lanes (§ Where the state lives).

## Implementation notes

- **Reused:** fe-git's worktree calls (card 4: `add_worktree_detached`, `remove_worktree`, `worktree_tree`, `freeze`, `delete_namespace`, `tree_id`, `changed_files`) and `Repo::text_at`; `lane_project` / `lane_project::project` (card 5) for every projection and for the ledger's hunks; `fe_editor::lane::Lane::{freeze, observe_tree}` (card 1) for the state moves; the workbench's own `BufferSet` (`ai_changes_buffers::with_editors`, `Made::lending`) for loading buffers and checking preconditions; `fe_project::fs_ops::trash` for an accepted deletion; `LaneStore::set_changeset`/`keep_turn` for the turn; `lane_record`'s `write_private` record writing and its worker; `lane_record_tests::{setup, draw}` (made `pub(crate)`) in the new tests.
- **`FileNow` moved** from `lane_record.rs` to `fe_editor::changeset::FileNow` (re-exported in lane_record) with `FileNow::check`, so `PatchChange::rechecked` and `Changeset` share one precondition check.
- **`BufferSet`** gains `held`, `file_now` and `delete`, defaulting to "absent / not done", so existing test sets keep their behaviour.
- **Accepting a deletion** moves the file to the Trash (`fs_ops::trash` from its folder); Revert Turn brings it back as an unsaved buffer holding the text, as an accepted new file is reverted by removing its buffer.
- **Worktree lanes' work persists as refs + ledger, not a patch**: `lane_record()` leaves their turns out of `<lane>.patch.json`; after the record is taken, `restore_lane_worktrees` re-projects each revision with undecided ledger entries, then freezes once.
- **Ledger matching**: a revision's ledger is the row diff of `r<k-1>`→`r<k>`; a rebuild projects `r<k-1>`+accepted → `r<k-1>`+accepted+pending, and decisions are read back one-for-one by order (or by texts if the re-diff split hunks differently).
- **Out-of-scope one-liners** (compile only): `LaneRecord` gained `worktrees`, so the two struct literals in `lane_record_tests.rs` and `lanes_tests.rs` gained `worktrees: BTreeMap::new()`; `lane_record_tests`' `setup`, `run`, `draw` were made `pub(crate)` to be reused rather than copied.
- **Open for card 19 / AG11:** `Workbench::end_worktree_turn(id, cx)` is the turn-end call (AG11 makes it at the prompt response); `Workbench::check_lane_tree` is the tree-id check the worktree watcher should call; `open_lane(.., Backing::Worktree, ..)` makes the worktree in the background, its path then at `LaneStore::worktree(id)`. Update lane stays card 19's.
- **Carried T2236 F1 (lanes.rs `open_to_review`):** the wait now compares `Pane::navigations` for ordinary files too, as `ai_changes_panel.rs:1233` and `hierarchy_panel.rs:983` do, so a tab the user shows mid-read ends the Review. Its regression test, `review_goes_no_further_once_a_tab_is_shown_while_it_opens_a_file`, sits beside T2236's Review tests in `agents_panel_tests.rs` (out of scope, test only), reusing their helpers. It failed before the fix. `ai_changes_panel.rs:1261` (`open_ai_file`'s non-SVG wait) still checks only `open_serial`. That file is out of scope, so it's left for a follow-up.
- **A rebuild keeps turns it already holds** (the record taken again as trust returns), and a ledger whose ranges or old texts aren't of `r<k-1>`'s text is logged and skipped rather than applied.
- **l10n:** three non-UI literals in `lane_worktree.rs` (ref namespace, turn id, state folder) are allowed in `crates/fe-workbench/l10n-allow.toml`.
- **What counts as the user's file** for the new-file and deletion checks (`Editors::file_now` / `held`): a buffer only read-only editors show (a pending new file's review copy) is skipped, and the disk is read instead. A buffer the changeset removed (Revert of an accepted new file) is also skipped while its tab waits to close, through `Made`'s private `gone` list. Without these two, the existing AI Changes new-file tests marked the file add/add stale against its own preview or its own reverted buffer.

### Review round 1 (codex, F1–F11)

- **F1 (overlapping turn ends):** the store's `lane_worktree::Jobs` keeps one freeze per lane, by ref namespace, with a ticket. A turn end while one runs is noted, and freezes again once that one is in. Cleanup of a cleared lane waits for its freeze. Test: `turn_ends_overlapping_freeze_one_revision_at_a_time`.
- **F2 (stale completions):** making, freezing, restoring and the tree check each capture their request: a ticket, the refs namespace (root key and lane number) and the newest revision. A result is applied only if those still hold. A worktree made for a request no longer awaited is removed again. A new store (another root) holds no jobs, so an old root's results land nowhere. Test: `work_asked_for_a_lane_no_longer_awaiting_it_lands_nowhere`. It calls the guard (`worktree_made`) directly, because the test executor can't stage the race deterministically.
- **F3 (renames):** hunk decisions are read through the projected proposal itself (`Shown::Hunks`), not the changeset path. `LedgerFile::dest` keeps where the user's file is now, and a rebuild projects there. `Changeset::rename_buffer` only moves existing files, so whole-file entries keep their path. Test: `decisions_after_a_rename_reach_the_ledger_and_a_restart`.
- **F4 (revert of a deletion):** `changeset.rs` checks `file_now` first. Absent: a buffer is made as before. Back with the deleted text: reverted, nothing made. Anything else: `RevertOutcome::Conflict`. Test: `changeset_whole_file reverting_a_deletion_leaves_a_path_the_user_filled_again`.
- **F5 (deletion and buffers):** `Editors::delete` trashes the file if it's on disk and removes its buffer (an editor's tab closes; a lane buffer is dropped at the next sync, and `Made::gone` covers the turn meanwhile). A file only an unsaved buffer holds is deleted as that buffer. Test: `an_accepted_deletion_takes_the_files_buffer_and_tab_too` (open file, then revert, then re-accept the unsaved buffer).
- **F6 (user file missing):** a hunks entry whose buffer can't be had is shown as a new file of the lane's text (`Shown::Whole`): counted, decidable, its decision applied to every undecided hunk. Once the file is back (the new file goes stale), the next count places the hunks on it (`Changeset::remove_undecided` then `add_file_seen`). Test: `a_change_to_a_file_the_user_deleted_is_shown_whole_then_placed_once_back`.
- **F7 (staleness):** `LedgerHunk::stale` and `stale` on `New`/`Deleted` are kept apart from the decision. A rebuild restores them stale for good: hunks through `ProposedChange::from_detached` (`stale`, no `at`), whole-file changes through the new `Changeset::set_stale`. Placement uses `lane_project::project` directly, so each placed hunk maps to its ledger hunk by base range. Test: `a_change_stale_once_is_stale_after_a_restart`.
- **F8 (empty first turn):** `LaneWorktree::freeze` returns `Freeze::Unchanged { tree }`, the base's tree before any revision, and the turn ends at it. Test: `an_empty_first_turn_ends_and_the_next_write_starts_another`.
- **F9 (clearing):** `LaneStore::clear` moves the refs into `Jobs::cleared`, which `lanes.json` keeps (`cleared`). `Workbench::clear_lane_worktrees` removes them with the root's own grant (not one a rebuild set) on each save and take. Each is dropped only when removal succeeds. `LaneWorktree::clear` passes over a worktree git no longer knows whose directory is gone, so a retry after success ends. The `git` field on `LaneWorktree` is gone. Tests: `a_cleared_lanes_worktree_stays_in_the_record_until_it_is_removed`, `a_restored_worktree_lane_cleared_at_once_is_removed`.
- **F10 (making fails):** `Workbench::open_worktree_lane` returns the lane and a task for the make (`MadeError`). `open_lane` with `Backing::Worktree` goes through it. A lane whose worktree can't be made, or is refused, ends and is cleared (`LaneStore::end_and_clear`), its number spent. A turn end while it is being made freezes once it is made. Tests: `a_worktree_lane_whose_worktree_cant_be_made_ends_and_is_cleared`, `a_turn_end_while_the_worktree_is_made_freezes_it_once_made`.
- **F11 (copies):** `fe_editor::lane_project::lf` is now `pub` (one word, outside scope) and used here in place of my copy. The repository fixture from `git_diff_tests.rs` moved to `tests::committed_repo` (canonical temp path), used by both (test-only, outside scope). Copies left for a follow-up, not this card's: `lf` at `crates/fe-workbench/src/agent_tools.rs:594` and `crates/fe-workbench/src/chat_apply.rs:511`; repository fixtures at `git_live_tests.rs:58`, `git_files_picker_tests.rs:33`, `source_control_views_tests.rs:48`, `sidebar_panels_tests.rs:148`, `git_panel_tests.rs:52`, `tests/title_bar_b3.rs:64`, `tests/git_card_markdown.rs:18`; and `git_diff_tests.rs:23`'s `git`, a copy of `tests::git`.
- **Other out-of-scope lines, test-only:** `lane_record_tests`' `set_root` and `close` made `pub(crate)`, and `cleared: Vec::new()` added to the two `LaneRecord` literals.

### Review round 2 (codex, F2, F5, F7, F9, F12; note on C1)

- **F12 and C1 (a rejected hunk coming back through a missing file):** a hunks entry whose user's file can't be had is still shown as the lane's text as a new file, but stale from the start (`Changeset::set_stale`), so it can only be rejected. Accepting it would have carried every earlier revision's text, rejected hunks included. Rejecting it rejects its undecided ledger hunks. Once the file exists again (`BufferSet::file_now` not `Absent`), the next count places that revision's own hunks on it, still undecided. Test: `a_rejected_hunk_does_not_come_back_with_a_later_revision_of_a_file_the_user_deleted`. The earlier `a_change_to_a_file_the_user_deleted_is_shown_whole_then_placed_once_back` now asserts the entry is stale and can't be accepted.
- **F7 (staleness through a missing file):** with the whole-file view stale and unacceptable, a stale ledger hunk can't be accepted through it, and its `stale` flag is never cleared, since the whole view's staleness is the file's absence and isn't copied to the hunks. Test: `a_stale_hunk_of_a_file_the_user_deleted_is_not_accepted_after_a_restart`.
- **F5 (lane buffers other lanes reference):** an accepted deletion that removes a buffer the lanes hold retires it (`LaneBuffers::retire`, called at the end of `with_editors` with `Made::gone`). A retired buffer is no longer the file's (`LaneBuffers::buffer`, `keys`), and the next sync lets it go although proposals reference it. Its existing detach path then detaches those proposals (`LaneStore::detach_buffer`), and they come back on the file's next buffer. Test: `a_deleted_file_another_lane_proposes_on_can_be_made_again`; it fails without the `retire` call. `lane_buffers.rs` is outside the listed scope: one field, one method, and one more condition in the sync's `extract_if`.
- **F2 (ownership):** `Jobs` has a `generation` (fresh from the ticket counter whenever a store is made or reset for a root), and `Jobs::renew` gives a new one, dropping in-flight requests but keeping `cleared`, when trust goes (`Record::Forfeited`, one line in `lanes.rs`). Making, restoring, the tree check and removals each check the generation they were asked under. Freezes check their ticket in `freezing`, which every reset or renewal empties, and tickets are never reused. A worktree being made is entered in `cleared` (saved in the record) before git starts, with the path it will have, and leaves it only once it is the lane's, or when git made nothing. A completion that lands nowhere (the root left, trust gone, the window closed) therefore leaves the worktree for the root's next owner to remove under its own grant. The one-shot `clear_in_background` with the old grant is gone. A process-wide `MAKING` set keeps cleanup off a path git is still making, whichever store asked. Tests: `a_worktree_made_after_its_root_is_left_is_removed_by_the_roots_next_owner`, `a_worktree_made_after_trust_went_is_not_the_lanes`, `a_tree_check_asked_under_an_ownership_since_over_lands_nowhere`, `a_freeze_asked_in_a_root_since_left_lands_nowhere` (the round 1 test, without its direct `worktree_made` call). The make tests make the worktree first, standing in for git having finished before the completion lands: in the test executor, leaving the root revokes the grant before the background make runs.
- **F9 (removal errors):** `LaneWorktree::clear` takes a failed removal of a worktree whose directory is gone as done only if `Repo::worktrees` no longer lists it (paths compared with their parents resolved). A locked one stays an error and in the record. Test: `a_locked_worktree_whose_directory_is_gone_is_not_taken_as_removed`.
