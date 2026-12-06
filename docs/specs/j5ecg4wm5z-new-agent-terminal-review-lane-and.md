---
task_uid: "01m7b0hcek4na08nj5ecg4wm5z"
task: "T1813"
rev: 6
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Test in crates/fe-workbench/src/lane_terminal_tests.rs: Update lane refused with an undecided revision"
    required: true
    manual: false
  - id: "C2"
    text: "Test in crates/fe-workbench/src/lane_terminal_tests.rs: after it, the user's changes are not in the next review"
    required: true
    manual: false
  - id: "C3"
    text: "Test in crates/fe-workbench/src/lane_terminal_tests.rs: a running terminal lane reviewed, decided, then written to again goes back to Working and to PendingReview at its next Review lane"
    required: true
    manual: false
---

# New agent terminal, Review lane and Update lane: a terminal lane in its worktree whose exit freezes a revision, agent.review_lane, and agent.update_lane with its imported revision (agent lanes card 19)

# New agent terminal, Review lane and Update lane: a terminal lane in its worktree whose exit freezes a revision, agent.review_lane, and agent.update_lane with its imported revision (agent lanes card 19)

Source: `docs/designs/agent-lanes.md` § Card breakdown, card **19** (the agent lanes design, Mac T1567, on main as e553a094a). The design files no cards itself; this is its card 19. Read the sections it cites before starting (quoted below or named).

Linux-OK: nothing in the card needs macOS; it builds and tests on Linux.

## The card, verbatim from § Card breakdown

**Wave D:**

19. **New agent terminal, Review lane and Update lane.** Size **s**. Deps:
    13, 18. ∥ with 20. Files: `crates/fe-workbench/src/terminal_panel.rs`
    (`agent.new_terminal`: a session with the worktree as cwd; its exit
    freezes a revision), `crates/fe-workbench/src/lane_worktree.rs`
    (`agent.review_lane`, `agent.update_lane` and its imported revision).
    Tests: Update lane refused with an undecided revision; after it, the
    user's changes are not in the next review; a running terminal lane
    reviewed, decided, then written to again goes back to Working and to
    PendingReview at its next Review lane.

### The breakdown's preamble, verbatim

Ordered; each card is at most m (about 2k lines with tests). **∥** marks
cards that can run in parallel with the others in the same wave once their
dependencies have landed. Files are where the card's change is; tests sit
beside them in each crate's `*_tests.rs` convention. Wave C's cards each
register commands or a panel through `workbench.rs` and the command
catalog, so parallel lanes there should expect small rebase conflicts in
those lists, not in each other's files.

## The AI agents record (`docs/decisions/50t8wt9we2-ai-agents.md`, T1779, helium 629e37c1)

The record lists card 19 as "done without" for Claude Agent (terminal lanes), but AG11 (T1792) uses Update lane before each prompt and the record's worktree starts as an imported revision "(agent-lanes' Update lane)". If the lead moves Update lane's core into card 18 or makes T1792 depend on this card, this card's `agent.update_lane` builds on it. No change to the card's text here.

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

### Terminal: the agent's own tab, silver-blue, read-only

- **Shows**: a terminal an agent runs commands in has its own tab, named
  `lane 2 · <command>`, its tab text and spinner silver-blue, and it takes
  no typing: keys don't reach the pty; selection, copy, scroll, vi copy mode
  and find still work. A terminal lane's own tab (the CLI agent the user
  talks to) is silver-blue and writable (open question 5).
- **Data**: `Session { lane: Option<LaneId>, read_only: bool, .. }`
  (`crates/fe-workbench/src/terminal_panel.rs`, today `Session { view,
  number, name, task }`), set when `LaneStore` opens the terminal (a terminal
  lane; later an agent task, or an external agent's `lane.run`); cwd the
  lane's worktree.
- **Reads it**: `terminal_panel.rs` (`fn tab_list`, the tab's colour and
  name) and `fe_terminal_view::TerminalView::set_read_only`
  (`crates/fe-terminal-view/src/view.rs`, new), which drops key input.
- **Gap**: no read-only mode in fe-terminal or fe-terminal-view today.

## Scope

- `crates/fe-workbench/src/terminal_panel.rs`
- `crates/fe-workbench/src/lane_worktree.rs`
- `crates/fe-workbench/src/lane_terminal_tests.rs`: new test file, declared from `lane_worktree.rs` (beyond the card's file list).
- `crates/fe-workbench/src/lib.rs`: puts `agent.new_terminal`, `agent.review_lane` and `agent.update_lane` in the command catalog (beyond the card's file list).
- `crates/fe-workbench/l10n/en-US/terminal.ftl`: `agent.new_terminal`'s title and its refusals (beyond the card's file list).
- `crates/fe-workbench/l10n/en-US/chat.ftl`: Review lane and Update lane titles and Update lane's refusal reasons, beside the other lane strings (beyond the card's file list).
- `crates/fe-workbench/l10n-allow.toml`: fe-workbench's literal lint is `all = true` (beyond the card's file list).

## Criteria

Each Tests item of the card, verbatim, as a criterion.

1. Test in `crates/fe-workbench/src/lane_terminal_tests.rs`: Update lane refused with an undecided revision
2. Test in `crates/fe-workbench/src/lane_terminal_tests.rs`: after it, the user's changes are not in the next review
3. Test in `crates/fe-workbench/src/lane_terminal_tests.rs`: a running terminal lane reviewed, decided, then written to again goes back to Working and to PendingReview at its next Review lane

## Notes

- Ready tasks T1595, T1596 and T1774 also touch `terminal_panel.rs`.

## Implementation notes

- Reused: card 18's freeze jobs (`Jobs`, `end_worktree_turn`, `freeze_done`),
  `Repo::freeze` for the user's tree (under `<lane namespace>/user`),
  `lane_project` (through `ledger_hunks` and `apply`) for Update lane's text
  merge, `add_lane_session`, `check_lane_tree`, `fe_project::ProjectWatcher`.
- The commands are in `workbench_commands.rs` (shared append-only).
- Fixed in passing: a revision whose hunks all came stale was dropped, because
  `Changeset::is_resolved` counts stale as resolved; its ledger stayed undecided.
- Review lane reuses `review_lane`'s flow, its chat-only gate lifted. A worktree
  lane's turn takes the AI Changes panel (`show_turn`), the one surface for its
  new and deleted files; `tally` reads its decisions into the ledger,
  `lane_record` leaves it out of the patches and `reject_lane_work` reaches it.

Review round 1:

- F1, F2, F4: Update lane merges each path's entry (kind, mode, text) from the
  frozen commits, and commits the imported revision from them
  (`Repo::commit_entries`), never from the live worktree: one commit after
  each change, all made before anything is written, so a write that fails
  partway records the commit of what was written with no git left to run (the
  user's tree not advanced). It costs three git runs a changed path.
- Rounds 2 and 3 (F7, F8): an entry removed or replaced is moved out to
  `<worktree>.displaced`, beside the worktree, with `fs_ops::move_into`, and
  checked there; it is kept until the lane is cleared, so a handle the agent
  still holds on it loses nothing (those writes aren't in a review). The new
  entry is moved in with `fs_ops::rename`. Both are one atomic rename that
  replaces nothing, also for putting an unexpected entry back, so there is no
  two-step install to half succeed. The path is briefly absent meanwhile.
- F3: `fe_project::beneath` has the Unix walk now; `search_replace.rs` and
  `chat_context.rs` use it instead of their own, and so does Update lane.
- F5: a tree check asked during a freeze runs once the freeze is in.
- F6: `lane_terminal_tests.rs` uses `workbench_on`, `worktree_path` and
  `lane_of` of `lane_worktree_tests.rs`.
- Left: `fe-project/src/beneath.rs`'s small `openat` family overlaps private
  helpers in `fs_ops.rs` (`mkdirat`, `unlinkat`, `symlinkat` around lines 2260
  and 2461), outside the scope.
- fe-git's new entry calls are tested through Update lane
  (`lane_terminal_tests.rs`, CRLF checkout, modes and links included).
