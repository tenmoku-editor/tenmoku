---
task_uid: "01m8tdw5b6y9kypkn3jqd4bq66"
task: "T2300"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-vim undo_tree_matches_neovim passes over tests/corpus/undo_tree.toml (\u003e= 20 cases recorded with nvim per docs/decisions/q3sndmknyh-line-end-motions-oracle-stamp.md, 0.12.4 stamp), with cases g_minus_crosses_to_the_abandoned_branch, g_plus_back_to_the_newest, counted_g_minus, earlier_count_steps_like_g_minus, later_count_steps_like_g_plus, undo_n_jumps_to_a_change, undo_zero_goes_to_the_original, u_after_g_minus_walks_that_branch, ctrl_r_after_undo_n_walks_that_branch, g_minus_at_the_oldest_stays, undo_n_unknown_fails (last key), marks_after_g_minus"
    required: true
    manual: false
  - id: "C2"
    text: "fe-vim ex_undo_matches_neovim passes with :undo {N} cases added to tests/corpus/ex_undo.toml (re-recorded); undo_to_a_change_number_is_refused is gone and no ':undo N: not supported' text remains in fe-vim's sources or catalogue"
    required: true
    manual: false
  - id: "C3"
    text: "fe-vim tests/undo_tree_times.rs passes (fake clock on the buffer): earlier_by_time_reaches_an_abandoned_branch, later_by_time_across_branches, writes_on_an_abandoned_branch_count (:earlier 1f / :later 1f reach a save made on a branch since abandoned), each pinned to an nvim probe written in the test's comment"
    required: true
    manual: false
  - id: "C4"
    text: "fe-vim tests/ex_undolist.rs passes: undolist_rows_are_the_leaves (one row per leaf, nvim's number/changes/when/saved columns and order, as probed), undolist_choosing_a_row_goes_there (its PickThen goes to that change as :undo N does), undolist_with_no_changes (nvim's message), undolist_abbreviation (:undol works, :undo is not it)"
    required: true
    manual: false
  - id: "C5"
    text: "Origins and conflicts: a test in tests/undo_tree_times.rs (another_origins_edit_is_kept) shows g-, :undo N and :earlier never step over or undo an Ai-origin edit, and one that would clobber it fails, changes nothing for the whole command and stops a | chain"
    required: true
    manual: false
  - id: "C6"
    text: "Existing vim tests pass: ex_earlier_later.rs, ex_undo_oracle.rs, line_undo_oracle.rs and undo_marks_oracle.rs; any existing expectation changed because the history is now a tree is listed in the spec notes with the nvim probe showing the new answer; earlier.rs, undo.rs and g_operators.rs module docs no longer call the history linear"
    required: true
    manual: false
---

# Vim over the undo tree: g- and g+ step through change numbers across branches, :undo {N} jumps to a change, :earlier/:later by count, time and write reach abandoned branches, and :undolist lists the leaves, recorded against nvim

# Vim over the undo tree: g- and g+ across branches, :undo {N}, :earlier/:later by count, time and write, and :undolist, as nvim

User request (2026-12-02): "Can we create an undo tree view like nvim?" Depends on the
fe-buffer undo tree card (change numbers, `undo_tree`, `set_redo_branch`, `text_at`).

## Today (main)

- `crates/fe-vim/src/ex/earlier.rs` (T484): `:earlier`/`:later` by count (N × `u`/`<C-r>`
  through `history::step_quietly`), by `s m h d` and by `f` writes, over the linear
  history; module docs say it can't reach an abandoned branch.
- `crates/fe-vim/src/g_operators.rs`: `g-`/`g+` are `vim.earlier`/`vim.later`, same code.
- `crates/fe-vim/src/ex/undo.rs`: `:undo {N}` (N > 0) is refused with ":undo N: not
  supported" (`tests/ex_undo_oracle.rs::undo_to_a_change_number_is_refused`).
- No `:undolist`. `:jumps`/`:changes` (`ex/jumps.rs`) show a `Pick` with nvim's columns;
  choosing a row runs the matching motion (`PickThen`).
- `history::steps` places carets from `state.carets` records after each `u`/`<C-r>` and
  keeps the undo marks (`history/undo_marks.rs`).

## What to build (nvim 0.12, `:help undo-branches`, `:help :undolist`)

- `g-`/`g+` (counted): go to the state with change number current−1 (+1) in the order
  made, across branches: after `ix` `u` `iy`, `g-` gives the text with x, then the
  original. Running out stops quietly (as now). `:earlier {N}` / `:later {N}` are N × `g-`
  / `g+` (no longer N × `u`).
- `:undo {N}`: go to the state after change N; `:undo 0` before the first change (as
  now). A number nvim hasn't got is E830 (probe the exact text); the old refusal goes.
- `:earlier {N}s|m|h|d` and `:later …`: by the time of the changes over the whole tree, as
  nvim picks the target state (probe with nvim, fit the rule, write it in the module docs).
- `:earlier {N}f` / `:later {N}f`: writes on abandoned branches count now (fe-buffer keeps
  their save numbers on the nodes); keep T484's counting rules where nvim agrees and
  rewrite the docs' "linear" caveat where it no longer applies.
- After any of these, `u` and `<C-r>` walk the branch arrived on (fe-buffer's
  `set_redo_branch`), and the caret and `'[` `']` marks are nvim's (oracle).
- `:undol[ist]`: a `Pick` like `:changes`, nvim's columns and order (`number changes  when
  saved`; one row per leaf; `when` as nvim prints it, "N seconds ago" for recent ones —
  probe the format); choosing a row goes there as `:undo {N}` (a new `PickThen` variant).
  With no changes, nvim's message (probe).
- Only `origin(actor)`'s tree is walked; another origin's interleaved edits are kept, and a
  step that would clobber one fails with the conflict (as `history::steps` does today),
  changing nothing for the whole command and stopping a `|` chain.
- `.` doesn't repeat any of these; none takes a range except `:undo` (`:{N}undo`, as now).

Clean room as for every fe-vim card: probe with `nvim --clean --headless` and read `:help`;
don't read or cite nvim's source. Recording convention: only nvim 0.12.6 is on the Mac;
per `docs/decisions/q3sndmknyh-line-end-motions-oracle-stamp.md`, set `support::NVIM` to
0.12.6 for the recording run, keep only this card's corpus changes with the 0.12.4 stamp,
and say so in the notes. An error flushes nvim's typeahead, so a failing command ends its
case. The oracle compares buffer, cursor, mode, registers and marks, not messages: messages
and `:undolist` rows are unit-tested.

## Tests

- New `tests/corpus/undo_tree.toml` (+ recorded `.expected.json`) and
  `tests/undo_tree_oracle.rs`: at least 20 cases, including the named ones in the
  criteria, over trees of 2-3 branches built with `x`, `i…<Esc>`, `dd`, `u`, `<C-r>`.
- `tests/corpus/ex_undo.toml`: add `:undo {N}` cases; `ex_undo_oracle.rs` drops the refusal
  test.
- `tests/undo_tree_times.rs` (fake clock on the buffer, as `ex_earlier_later.rs` does):
  `:earlier 10s`, `:later 1m`, `{N}f` over branches, writes on an abandoned branch.
- `tests/ex_undolist.rs`: rows, columns, order, the choose action, the empty message.
- Existing `tests/ex_earlier_later.rs` stays green; any case whose expectation changes
  because the history is now a tree is listed in the spec notes with the nvim probe that
  shows the new answer.

## Out of scope

The panel (card 3), `:UndotreeToggle` (card 3), `U` (unchanged), persistent undo format.

## Implementation notes

**How nvim picks the state.** Fitted from `nvim --clean --headless` probes (timed with
`vim.uv.sleep`, writes with `:w`) and written out in `crates/fe-vim/src/ex/earlier.rs`'s
module docs; `history::plan` implements them. In short: nvim keeps a current change number,
a current second (just after making change N, N's second + 1; after undoing or redoing N,
N's second) and a current write (set by a save, moved by undoing or redoing a node that
holds saves, left alone by a new change). The target is that ± the count; an exact change
or write number goes there on any branch; otherwise the closest node in the direction
(back: number ≤ current; forward: greater), ties to the first in a walk from the root
taking the newest child first (seconds: back the lowest number, forward the highest). Back
lands before that node, with the redo branch pointing at it; forward lands after it. A
scratch differential harness (not committed) ran 600 random sequences of `x`/`dd`/`o`/`u`/`<C-r>`/`g-`/`g+`/`:undo N`/`:earlier`/`:later` by count and
by write through fe-vim and nvim: all agree except the limits below.

**Reused, not copied.** fe-buffer's `undo_tree`/`UndoTree::path`, `begin_undo_to`/
`end_undo_to` (the whole walk checked before a step, so a conflict changes nothing) and
`set_redo_branch`; `EditorModel::undo_to` for the whole walk, which checks every step
first and then takes back and makes again the very nodes the tree's path names, through
fe-buffer's `undo_node`/`redo_node` and the editor's caret handling, not whatever plain undo
or redo would pick (review F1, both rounds: they differ for a transaction set aside and for
a state held with a later change, `UndoNode::with`;
`undo_tree_times::a_walk_steps_the_changes_its_path_names` and
`a_walk_reaches_states_held_with_a_later_change`, the latter with a conflict after a step
that alone could be taken). `undo_marks` then puts back each step's marks in turn over the
steps it returns; `history::steps`' caret placing, factored out as `history::land` and used
by both `u`/`<C-r>` and the walk; `undo_marks::outgoing`/`reverted` per step;
`motion::valid_goals` and `Cursor::vertical` for the goal column a walk keeps (nvim keeps
`curswant` through `g-`/`g+`/`:undo N`/`:earlier`, where `u`/`<C-r>` reset it, even with
nothing to undo); `Pick`/`PickRow`/`PickThen` as `:jumps`/`:changes` use them, with a new
`PickThen::Undo(N)` that runs `:undo N`; `messages::coded` for E830. `history::step_quietly`
and the linear plan in earlier.rs are gone.

**Changed expectations in `tests/ex_earlier_later.rs`** (T484's, now nvim 0.12.6's answers
on the same keys, each change its own undo block):

- `earlier_by_seconds_uses_entry_times`: changes `x`, `jx`, `jx`, `ggx` 0, 5, 20 and 30 s
  in. nvim: `:earlier 10s` → `bc|ef|ghi` (was `bc|ef|hi`: just after a change the current
  second is the one after it, 31 s, and 21 s is nearest the change made at 20 s, so before
  it); `:earlier 10s` → `bc|def|ghi`; `:later 15s` → `bc|ef|hi`; `:later 9s` →
  `c|ef|hi` (was: stays); `:later 1h`, then `:earlier 25s` → as `xjxjxggxuuu` (was `uu`).
- `earlier_1f_goes_to_the_previous_write`, no write at all (`xjxjx`): `:earlier 0f` →
  `abc|def|ghi` (was: stays).
- `writes_count_in_the_order_they_were_made` (`x :w jx :w jx :w 2u :w`): the fifth
  `:earlier 1f` → `bc|ef|hi` (was `abc|def|ghi`), and the `:later 1f` round from there →
  `bc|def|ghi`, `bc|ef|ghi`, `bc|ef|hi`, `bc|def|ghi`, `bc|ef|ghi`; after `:later 2`,
  `:later 1f`: `:earlier 2f` → `abc|def|ghi` (was `bc|ef|ghi`) and `:later 0f` →
  `bc|ef|hi` (was `bc|ef|ghi`).
- `later_past_the_newest_stops_quietly`: `xjxjx :later 0f` → `abc|def|ghi` (was: stays).
- `a_conflict_part_way_fails`: the walk now changes nothing at all when a later step
  conflicts (was: its first steps taken), as the spec asks; the `|` case pipes a `:s` that
  must not run. nvim has no other origin to probe.

**What fe-vim keeps of the place (review F2, F6).** `history::UndoKept` holds, for each
origin apart (change numbers are each origin's own; F6,
`undo_tree_times::each_origin_keeps_its_own_place`), the second and the write fe-vim's own
steps left, the write with the state and the last change number then. It also holds a
`fe_buffer::Subscription`, taken at fe-vim's first step through the history and drained at
every vim command and step: an `Edited` event of kind `Undo` or `Redo` that fe-vim didn't
make forgets that origin's write, even when the editor's Undo and Redo come back to the same
state (F2 round 2, `a_round_trip_outside_vim_counts_from_the_newest_write`; round 1's
`a_step_outside_vim_counts_from_the_newest_write`). New changes keep it (nvim's changes
don't move it); a save drops it; a copied `VimState` watches nothing and so forgets the
writes. After that `{N}f` counts from the newest write, as earlier.rs documents. The second
is dropped by any change to `history_revision`, as before.

**`'[` and `']` (review F4).** The oracle records `a`-`z` and the visual marks only, so the
`*_extent_*` cases in `undo_tree.toml` jump to `'[`/`']` after `g-`, `g+`, `:undo N` and
`:earlier`, over changes of several rows, and compare the caret.

**Recording.** Corpora were recorded with the repo's recorder per
`docs/decisions/q3sndmknyh-line-end-motions-oracle-stamp.md`: `support::NVIM` set to
"0.12.6" for one `cargo nextest run -p fe-vim --run-ignored only -E
'test(=oracle::record_corpus_with_neovim)'` run, then only `ex_undo.expected.json` and
`undo_tree.expected.json` kept, restamped 0.12.4; every other rewritten corpus and the
`NVIM` edit were checked out. g+ cases avoid `:`/`<C-r>` in the same keys, which the
corpus loader's clipboard check would read as register `+`.

**Limits and follow-ups.**

- `docs/vim.md` (in scope from rev 3): `undolist` and the `undo 3` refusal left the
  "Unsupported ex commands" list, which `ex_unsupported_doc` checks; the ex table gains
  `:undol[ist]` and `:undo {N}`, and the Undo limitation now describes the tree walk and
  its per-origin limit.
- Local time (review F3, scope widened at rev 4): `kiln_platform::local_time::utc_offset`
  (`kiln/crates/kiln-platform/src/local_time.rs`, libc target-gated, the only OS cfgs in
  kiln-platform/src as `scripts/check_kiln_boundary.py` wants) gives the zone's offset at a
  moment from the C library's `localtime_r` (`_localtime64_s` on Windows), and fe-gpui's
  editor passes it to the new `VimState::set_utc_offset` when it makes the vim state
  (`crates/fe-gpui/src/vim.rs`, `sync_vim`). Tests rerun their own binary in a child with
  a POSIX `TZ` 5:30 east: `local_time::tests::the_offset_is_the_time_zones` (also 3 west
  and UTC) and fe-gpui's `vim::local_time_tests::undolist_shows_local_times`, which lists a
  change made at 2001-09-09 01:46:40 UTC as 07:16:40 through the editor's own state.
- `x` on an empty row: nvim numbers an (empty) change for it, fe-buffer makes none, so
  change numbers after one differ from nvim's. Pre-existing; the corpus avoids it.
- `u` after a linewise delete: nvim keeps the current column clipped to the row
  (`$x g- dd u` on `abcd` → column 2), fe-vim puts back the caret from before the delete
  (column 3). It shows only when the goal column differs from the caret's own; reachable
  before this card (`$` then `j` onto a shorter row), more often now that walks keep the
  goal column. Follow-up for `history::land`/the delete's caret record.
- Civil-date copies (review F5): `civil` in `crates/fe-vim/src/ex/undolist.rs:117`
  duplicates `crates/fe-workbench/src/agent_audit.rs:239` and the inline calculation in
  `crates/fe-workbench/src/git_blame.rs:865`. The only crates fe-vim and fe-workbench
  share are fe-buffer, fe-text, fe-command, fe-editor and kiln-l10n, none in scope; the
  proposed home is beside `kiln_platform::local_time` (which now has the inverse,
  `days_from_civil`), for a follow-up. The same follow-up can move the three existing
  `localtime_r` copies, left as they are on the lead's call, onto `local_time`:
  `crates/fe-workbench/src/local_history_view.rs:60` (and its Windows twin at :75),
  `crates/fe-workbench/src/plugin_log.rs:153` and `crates/fe-project/src/fs_ops.rs:1270`.
- `:earlier 99999999999999999999s`: nvim's count overflows and it stays; fe-vim saturates
  and goes before the first change.
