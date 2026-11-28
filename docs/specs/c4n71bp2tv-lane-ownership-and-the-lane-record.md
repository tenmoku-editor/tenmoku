---
task_uid: "01m7chd7gk4tkhdsc4n71bp2tv"
task: "T361"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Test in crates/fe-workbench/src/lane_record_tests.rs: two windows on one root (one owner; the other refused `lane.open`; the lock passed on when the owner closes)"
    required: true
    manual: false
  - id: "C2"
    text: "Test in crates/fe-workbench/src/lane_record_tests.rs: a restored hunk whose text the user edited coming back stale"
    required: true
    manual: false
  - id: "C3"
    text: "Test in crates/fe-workbench/src/lane_record_tests.rs: a repeated text not re-anchored"
    required: true
    manual: false
  - id: "C4"
    text: "Test in crates/fe-workbench/src/lane_record_tests.rs: a pending new file and a pending deletion surviving a restart"
    required: true
    manual: false
  - id: "C5"
    text: "Test in crates/fe-workbench/src/lane_record_tests.rs: and each coming back stale when its precondition broke meanwhile"
    required: true
    manual: false
---

# Lane ownership and the lane record: LaneOwners and lanes.lock, a window-local store for non-owners, lanes.json and patch files through a worker, trust-gated, restore through lane_project (agent lanes card 7) (Mac T1802)

# Lane ownership and the lane record: LaneOwners and lanes.lock, a window-local store for non-owners, lanes.json and patch files through a worker, trust-gated, restore through lane_project (agent lanes card 7)

Source: `docs/designs/agent-lanes.md` § Card breakdown, card **7** (the agent lanes design, Mac T1567, on main as e553a094a). The design files no cards itself; this is its card 7. Read the sections it cites before starting (quoted below or named).

Linux-OK: nothing in the card needs macOS; it builds and tests on Linux.

## The card, verbatim from § Card breakdown

**Wave C, after 6 (all ∥ with each other unless a dependency says so):**

7. **Lane ownership and the record.** Size **m**. Deps: 5, 6. ∥. Files:
   `crates/fe-workbench/src/lane_record.rs` (new: `LaneOwners` and
   `lanes.lock`; the window-local store for a non-owner; `lanes.json` and
   `<lane>.patch.json` with base texts, written through a worker in
   `chat_store_worker.rs`'s pattern, trust-gated, memory-only when
   untrusted; whole-file operations saved with their texts and
   preconditions; restore through `lane_project` and the restart
   reconciliation), `crates/fe-workbench/src/lanes.rs` (owner or local).
   Tests: two windows on one root (one owner; the other refused
   `lane.open`; the lock passed on when the owner closes), a restored hunk
   whose text the user edited coming back stale, a repeated text not
   re-anchored, a pending new file and a pending deletion surviving a
   restart, and each coming back stale when its precondition broke
   meanwhile.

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

### Where the state lives

- **One owner per root.** A root's lanes belong to one window at a time:
  the first window to open the root takes its lanes by an exclusive lock,
  `<state_dir>/lanes/<layout_key(root)>/lanes.lock` (an advisory file lock
  for other processes, and a `LaneOwners` global keyed by canonical root
  for other windows of this one). The owner holds a `LaneStore` (an entity
  on its `Workbench`) that reads and writes the record, gives numbers, and
  makes and clears worktrees; only the owner does any of these.
- **Other windows on the root** get a window-local `LaneStore`: lane 1
  only (their chat), memory-only, never written, numbered apart from the
  record and shown as `lane 1 (this window)`. `agent.new_terminal` and
  `lane.open` are refused there with a toast naming the owning window. When
  the owner closes, the lock goes, and the next window that opens the root
  takes it and restores the record; a window already open on the root keeps
  its local store until reopened (open question 2 asks whether to share).
- **Persisted across restarts** as `lanes.json` beside the lock (the chat
  store's layout, `docs/decisions/5at38c8v89-ai-chat.md` § 11): each lane's
  id, name, agent, sessions, kind, backing, state and start time, and for a
  worktree lane its revisions' refs, plus the next number. Written atomically by the
  owner after each change, 0600.
- **Pending work persists with it**: an overlay lane's undecided hunks as
  detached hunks and its whole-file operations with their texts and
  preconditions (§ Isolation › Detached hunks), a worktree lane's as its
  frozen revisions and decision ledger (§ Isolation › Worktree lanes).
- **Untrusted folders: memory-only**, as their chats are: no `lanes.json`, no
  lock file (the in-process `LaneOwners` still picks one owner), no
  worktrees, and a lane's work is gone with the window. Terminal lanes are
  refused there (they need a worktree on disk).

### Detached hunks: persisting and restoring without guessing

A restart, or the last editor on a file closing (§ What a lane owns),
needs an overlay lane's undecided work to outlive its anchors. It is never
found again by searching for its old text alone, nor by trusting whatever
alignment a diff happened to choose: an equal text elsewhere is not the same
place. Only undecided work is saved; the owner rewrites the file after each
proposal and decision.

- **What is saved**, in `<lane>.patch.json`, per file:
  - for hunks: the file's whole **base text** (the buffer's text the hunks'
    ranges are in: when the proposal was made, or when it was detached),
    each hunk's range in that base, its old and new text, and its status,
    `Stale` kept as stale;
  - for whole-file operations (§ New and deleted files): the operation
    (`New` or `Deleted`), a new file's whole text, a deletion's expected
    text, and whether it is already stale.
- **Restoring hunks** is the projection with the saved base as base, the
  base with the saved hunks applied as the lane's text, and the text as it
  is now (the open buffer, or the file on disk) as current, under the
  placement rule below; a hunk saved stale stays stale.
- **Restoring whole-file operations** checks each precondition again
  against the text as it is now: a new file whose path now exists, or a
  deletion whose expected text no longer equals the file's (or whose file is
  gone, which decides it as no change), comes back stale or decided as
  § New and deleted files says; one saved stale stays stale.
- **The placement rule**, used by restore and by every projection
  (`lane_project`): a hunk's **window** is the full lines its base range
  touches plus one whole line on each side (or the start or end of the
  text); for an insertion, the line it is in plus one on each side. If
  current equals base, every hunk is placed at its base range (there is no
  alignment to choose). Otherwise a hunk is placed only if both hold:
  1. its window lies inside a single unchanged run of the base→current
     diff and touches no changed region (the start or end of the text is
     not a change); and
  2. the window's text occurs exactly once in base and exactly once in
     current, at the position the diff maps it to.
  Otherwise it is stale. So with base `x\nx\n` and current `x\n`, a hunk on
  either `x` is stale (neither window is in current), not moved onto the
  survivor; text the user moved is a deletion and an insertion in the diff,
  so a hunk on it is stale; repeated text with the same neighbours is never
  unique, so is stale whenever anything changed around it.
- **`ProposedChange` can't express this today**: its constructors read old
  text from the snapshot they are given and have no stale hunk. Card 3 adds
  `ProposedChange::from_detached(current, hunks, origin)`, taking per hunk
  `DetachedHunk { at: Option<Range<usize>>, old_text, new_text, stale:
  bool }`: `at: None` or `stale: true` makes a hunk that is `Stale` for good
  (shown, rejectable, never acceptable), and a placed hunk whose `old_text`
  doesn't match the text at `at` is refused, not silently re-anchored.
- **Insertions** have no old text to mismatch, so only the placement rule
  decides them: an insertion beside or inside anything the user changed is
  stale, as is one whose surrounding lines aren't unique.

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

- `crates/fe-workbench/src/lane_record.rs`
- `crates/fe-workbench/src/lane_record_tests.rs`: new test file, declared from `lane_record.rs` (beyond the card's file list).
- `crates/fe-workbench/src/lanes.rs`
- `crates/fe-workbench/src/lib.rs`: declares the new module (beyond the card's file list).
- `crates/fe-workbench/l10n/en-US/chat.ftl`: the refusal toast naming the owning window (§ Where the state lives), beside lane 1's chat strings (beyond the card's file list).
- `crates/fe-workbench/l10n-allow.toml`: fe-workbench's literal lint is `all = true` (file names `lanes.json`, `lanes.lock`, `.patch.json`) (beyond the card's file list).

## Criteria

Each Tests item of the card, verbatim, as a criterion.

1. Test in `crates/fe-workbench/src/lane_record_tests.rs`: two windows on one root (one owner; the other refused `lane.open`; the lock passed on when the owner closes)
2. Test in `crates/fe-workbench/src/lane_record_tests.rs`: a restored hunk whose text the user edited coming back stale
3. Test in `crates/fe-workbench/src/lane_record_tests.rs`: a repeated text not re-anchored
4. Test in `crates/fe-workbench/src/lane_record_tests.rs`: a pending new file and a pending deletion surviving a restart
5. Test in `crates/fe-workbench/src/lane_record_tests.rs`: and each coming back stale when its precondition broke meanwhile

## Notes

- `lane.open` as a kiln command is card 20's; here "refused `lane.open`" is the `LaneStore` refusal that `lane.open` and `agent.new_terminal` will call, tested directly.
- The advisory lock can use std's `File::try_lock` as `kiln/crates/kiln-core/src/layout.rs:211` and `crates/fastedit/src/ipc.rs:276` do: no new dependency.
- The worker follows `chat_store_worker.rs`'s pattern (§ Where the state lives); trust from `trust.rs`.

## Implementation notes

- **Claiming without touching `workbench.rs`.** `lane_record::init` (called from `lib.rs`'s `init`) follows each new `Workbench` as `chat_panel::init` does: it claims the root's lanes when the window opens, again on `RootChanged`, and on every trust decision (`kiln_shell::trust::observe`, which also refreshes the worker's trust for every record folder it knows, by root, shown in a window or not). The in-process claim is given back by dropping the store (`OwnerGuard`'s `Drop`), so closing the owner's window passes it on.
- **The lock lives on the worker.** `lanes.lock` is taken and given back by `RecordWorker` jobs, in its queue: a closing owner's or a departing root's saves run while it still holds the lock, and every save checks the claim holding it as well as the folder's trust generation. Until the lock is held in a trusted folder no lane opens (`Refused::Pending`). A claim whose lock another process holds (at the first claim or when trust comes later) makes the store the window's own (`Refused::NotOwner(OwnedBy::Process)`), lane 1 alone, and gives the in-process claim back; so does any other move to a window's own store.
- **Replies** to a take are checked against the request's number, which survives the store starting afresh for a new root, and the owner's claim, so a reply for a root already left is dropped.
- **Leaving a root** writes its record a last time, takes the shown turn off lane 1 (it was the old root's chat's), and starts the new root's store with lane 1 alone; a window that had no folder keeps what it had.
- **The record is read once per root**, when the lock is first taken. Lanes opened while the folder wasn't trusted, and lane 1 once used, keep their numbers and work; a saved lane whose number one took is numbered after both, its sessions held by a live lane of the same agent left to that lane. A record whose lanes can't all be numbered is not taken in and is kept as it is (`Failed`).
- **Trust going gives the lock back for good** (`Record::Forfeited`): another process may own the root before trust comes back, so the window writes nothing for that root again, and opens no lane while it is trusted (`Refused::Reopen`), until the folder is opened again (round-3/4 review F13, its "require reopening" option). While untrusted it keeps its lanes in memory as any untrusted window does.
- **A lock that can't be made or taken** (`RecordError::Lock`, `Record::Unlocked`) confirms no ownership: no lane opens (`Refused::Pending`), and the next change asks for it again; a record that can't be read with the lock held (`Failed`) still lets lanes open.
- **Writing**: the owner's record is written whenever its `LaneStore` notifies (`lane_record::init` observes it), so every change to the lanes is saved, the Agents panel's clearing included; a failed take doesn't notify, so it isn't asked for again in a loop.
- **A record that can't be read** (a parse error, another version, an unreadable or malformed patch, an I/O error) leaves the store `Failed`: nothing is written over it, and the next change reads it again.
- **Acceptance persists**: `lanes.json` keeps, per lane, whether it has accepted a hunk since its turn last started with nothing pending (`LaneRecord::accepted`), restored into `LaneWork::settled`, so deciding the rest after a restart picks Accepted.
- **Naming the owner.** GPUI's `Window::window_title` is macOS-only, so the refusal names the owning window by the file its workbench shows (its active editor's), which its title shows too, and falls back to "another window" (or "another Tenmoku window" for another process). A local store asks `LaneOwners` for the current holder at refusal time.
- **Restoring hunks** (`PatchChange::restore`) places each saved hunk's own base range with `lane_project::Placement` and builds the proposal through `ProposedChange::from_detached`; it doesn't re-diff the saved base against "base with hunks applied", since that lets the diff's alignment pick a place for repeated text, which § Detached hunks rules out. Card 8 (`LaneBuffers`) calls it when a buffer takes a file; until then restored work is kept in `LaneWork::detached`, counted (stale ones as conflicts too), and written back as it is.
- **Whole-file operations** are checked again as the record is read, against the open buffer's text where an editor has the path, else the disk as the worker read it (`FileNow`: absent, text, or unknown, which breaks every precondition and drops nothing), and again against open buffers each time the lane is counted. Add/add and delete/modify come back stale, and one saved stale stays stale. A deletion of a file gone from disk with no buffer is kept pending, not dropped: accepting it changes nothing and decides it, and a buffer for the path that comes later (a hot-exit backup restored after the record) still breaks it. A dangling symlink is `Unknown`, not absent. `Changeset` has no deletions yet (card 18), so live deletions only come from a record; live new files are gathered from each turn's changeset.
- **Restart reconciliation** is `Lanes::restore`'s, with each lane's pending count taken from its patch. An external lane restored with nothing pending goes Abandoned, then Rejected at the first count, as the lifecycle table's "with none pending" rows say.
- `l10n-allow.toml` needed no entries: the file names are plain literals and the patch file name's format string has no words outside its placeholders.
- **Follow-ups**: T380 (round-4 F17) counts and records the API chat's own `ChatProposals` (outside `LaneWork` by T350/T620's design); T381 (round-4 F18) threads the `lane 1 (this window)` label through the lane views other cards added.
- **Known limit, T366:** leaving a root while its lock is still being taken or after its record failed to read doesn't save lane 1's work then into the departing root's record (round-2 review F15, medium, filed as T366 per the review process).
