---
task_uid: "01m7th4fggdpr6k452sak92pyk"
task: "T698"
rev: 6
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "notebook_tests::headers_only_for_python_files_with_markers: a Python file with `# %%` markers gets a lens header above each marker with Run Cell and Run Below (markdown cells none); a file without markers, or a non-Python one, or editor.notebook_cells off, gets no header, no `notebook` key context and no kernel."
    required: true
    manual: false
  - id: "C2"
    text: "notebook_tests::shift_enter_runs_cell_and_advances: shift-enter in a gated editor runs the caret's cell, shows its stdout under it as a block, and moves the caret to the next cell's first row; at the last cell it appends a new `# %%` cell."
    required: true
    manual: false
  - id: "C3"
    text: "notebook_tests::run_below_queues_cells_in_order_and_shows_states: Run Below on cell 2 of 4 runs 2, 3, 4 in order with Queued, Running and a duration in the headers."
    required: true
    manual: false
  - id: "C4"
    text: "notebook_tests::errors_render_with_clickable_traceback_rows: an exception renders `ename: evalue` and traceback rows in the error tint; a click on a row naming this file's line jumps there."
    required: true
    manual: false
  - id: "C5"
    text: "notebook_tests::outputs_follow_edits_and_go_stale: an edit above a cell moves its output with it; an edit inside the cell marks it Stale and keeps the output; deleting the marker line drops it; the buffer text is never modified by running."
    required: true
    manual: false
  - id: "C6"
    text: "notebook_tests::restart_clear_and_interrupt: restart_kernel starts a fresh namespace (a name defined before is undefined after) and marks outputs stale; clear_outputs and clear_cell_output remove blocks; interrupt stops a running cell."
    required: true
    manual: false
  - id: "C7"
    text: "notebook_tests::untrusted_folder_and_untitled_buffer_do_not_run: no process starts in an untrusted root (the header offers Trust this folder) or for an untitled buffer, and a dead kernel gives one toast, not one per queued cell. Excepted: a kernel already running when its root is made untrusted while a child folder stays trusted (review F16, overridden by the user, fixed by T786)."
    required: true
    manual: false
  - id: "C8"
    text: "crates/fe-config/tests/notebook_cells_setting.rs `notebook_cells_defaults_on_and_parses`: editor.notebook_cells defaults to true and round-trips through user and project settings."
    required: true
    manual: false
  - id: "C9"
    text: "The command catalogue pins in command_catalog_tests.rs list the new notebook.* commands and the default keymap binds shift-enter and ctrl-enter only in `editor \u0026\u0026 notebook`; any key conflict found in the keymap is named in the hand-in."
    required: true
    manual: false
---

# Notebook cells II: cell headers with Run Cell and Run Below, shift-enter, text and error outputs under the cell (Mac T1980)

# Notebook cells II: cell headers, Run Cell / Run Below, shift-enter, text and error outputs under the cell

Phase 2 of 3 of "Python notebook cells in a plain .py file". Depends on nb1 (the `notebook_cells` parser and the `Kernel`). Outputs are NOT saved into the file and nothing here writes to the buffer.

## Survey notes (read these first)
- Cell headers are lens rows: `fe-gpui/src/lens.rs` `LensProvider` (a clickable row above a buffer row; items `·`-separated, `LensItem { title, invocation: Option<Invocation>, warning }`), added with `EditorView::add_lens_provider`; the merge-conflict lens (`git_conflicts*.rs`) and the LSP code lens are the models for a workbench-side provider keyed by `BufferSnapshot::version`. A header sits above each `# %%` row: `Run Cell · Run Below` (markdown cells: no items), then the state: `Running…`, `Queued`, `3 ms`-style duration or `Failed`, `Stale` (the cell's code changed since its output).
- Outputs are `HostBlock`s (`fe-gpui/src/view/host.rs`, `set_blocks`): `HostBlockKind::Lines { lines, tint, words }` text rows on a tinted band, `above` = the buffer row after the cell (the next marker row, or the row count for the last cell), `rows` the line count capped at `MAX_OUTPUT_ROWS` (30) with a final row `… N more lines` (a click on the header's `Show all` raises the cap for that cell). Errors use `Tint::Error`, stdout the plain band, stderr `Tint::Warning`. The block ids are stable per cell (marker anchor) so a refresh does not flicker. Check how `peek.rs` and `diff_view/inline.rs` merge their blocks with others (blocks are replaced wholesale by `set_blocks`, so the workbench must merge notebook blocks with any other owner's: find who else calls `set_blocks` on a file editor today and keep them).
- Per-editor state is anchored: each cell's output follows its `# %%` line's anchor through edits (`fe_buffer::Anchor`), is marked stale when the cell's rows change after the run, and is dropped when its marker line is deleted. Re-parse on buffer version change (debounced the way `markdown_preview.rs` re-renders, `DELAY`).
- Running only in a trusted folder; in an untrusted one the header's items are replaced by `Trust this folder to run cells` that opens the existing trust prompt (see `trust.rs` and how tasks refuse).

## What to build (`crates/fe-workbench/src/notebook.rs`)
1. Feature gate: on for an editor whose language is Python and whose text has at least one cell marker (`parse_cells` non-empty), and the setting `editor.notebook_cells` (bool, default true) is on. No marker, no headers, no key binding, no kernel.
2. Commands (typed, in `workbench_commands.rs`, titles in `l10n/en-US/commands.ftl`): `notebook.run_cell` (run the cell containing the caret), `notebook.run_cell_and_advance` (run it and move the caret to the next cell's first body row; at the last cell it appends a new `# %%` cell after it, as VS Code does), `notebook.run_below` (the caret's cell and every code cell after it, queued), `notebook.run_all`, `notebook.interrupt`, `notebook.restart_kernel` (kills the kernel, keeps outputs but marks them stale, next run starts a fresh one), `notebook.clear_outputs` (all outputs of the file; `notebook.clear_cell_output` for one). All are in the palette only when the gate is on; the key context flag `notebook` (via `EditorView::set_key_context_flag`) is set on a gated editor so bindings do not leak into other editors.
3. Keys in `fe-keymap/keymaps/fastedit.toml` (context `editor && notebook`): `shift-enter` run_cell_and_advance, `ctrl-enter` (cmd-enter on macOS is taken, check the keymap file for conflicts and report them in the hand-in) run_cell. Vim: the bindings apply in normal mode too; in insert mode `shift-enter` still runs the cell; check `vim_key_fallback_tests.rs` to see where a binding is shadowed by vim and test one case.
4. One kernel per file (key: the editor's buffer path; an untitled buffer has no kernel, the headers show the commands disabled with `Save the file to run cells`), started lazily on the first run with the interpreter nb1 resolves, killed when the file's last editor closes and when the workbench quits (`process_group` quit hook as RunProcess does).
5. Output handling: stream text appends to the cell's block (merging chunks, `\r` overwrites the current line as a terminal progress bar does, ANSI colour codes stripped, not interpreted); `result` is appended as `Out: <repr>`; `error` renders `ename: evalue` then the traceback lines, `Tint::Error`; each traceback line that names `File "<this file>", line N` is a click target jumping to that row (rows in a file with the same path only). A rerun of a cell replaces its output when its first event arrives.
6. Status: the status bar shows `Kernel: idle | busy | dead` for a gated editor (use the existing status-item mechanism, see `status.ftl`), and a dead kernel raises one toast naming the exit status (`toast.ftl`), not one per queued cell.
7. Accessibility: each output block's text is reachable as the editor's AccessKit text does for block rows today (check `a11y_*` tests for lens/block rows; match what they do, do not add a new a11y surface).

## Scope notes
`pane.rs` or `editor_menu.rs` may need a line to attach the provider when an editor opens (find where `add_lens_provider` is called for the conflict lens and follow it); if a file outside the scope is needed, stop and ask for a scope add.

## Linux
Headless GPUI tests with a real `python3` kernel (the Linux CI has it). Visual check is a manual note for the lead (`Check cells in the running app` human card is the lead's to file; do not file it).

## Later (not here)
Images (nb3). Cell folding, a cell toolbar with move up/down, markdown cell rendering (could reuse the reading mode's Markdown block later), `# %%` cells in other languages, notebook-wide variable inspector, saving outputs.

## Helium filing note

- Lent from the Mac as y151, the user's request (notebook cells NB1-NB3, test coverage COV1-COV3, reading mode).
- **Never touch crates/fe-workbench/src/lsp_consent*.rs** (Mac T1978 and T1701 own it).
- linux-ok: headless tests. The macOS gate runs when the batch lands on the Mac.
- Builds and loops: CARGO_TARGET_DIR inside your worktree, never /tmp.
- Golden and pin tests: a new setting changes the settings schema/template goldens, settings_model.rs and the
  l10n files; a new command changes typed_command_ids_tests.rs and command_catalog_tests.rs; a new binding can
  break binding-count tests in fe-gpui. The lead pre-added the ones it knew of. If another golden or pin
  fails, widen your scope with `rgt task respec --scope` (it replaces the list, so pass the whole list) before
  you finish, and say why in the spec's Implementation notes.
- Workbench-wide settings reach live state only through workbench_root.rs reload_settings; per-editor fields
  ride EditorView::set_wrap_settings/apply_settings. If you need a file that's out of scope for that, respec first.
- Ask the lead (`herdr agent prompt wR7:p1 ...`) before rgt finish if anything in the criteria can't be met as written.
- Shift-enter and ctrl-enter already have bindings in fastedit.toml (other contexts): check the `editor && notebook` context wins only where it should and name any clash in the hand-in.

## Implementation notes

- **Reused.** nb1's `notebook_cells::{parse_cells, cell_source}` and
  `notebook_kernel::{Kernel, TrustedFolder, interpreter, script_dir,
  write_script}`; fe-gpui's `LensProvider` (as `git_conflicts.rs` and
  `lsp_lenses.rs` use it), `HostBlockKind::Lines` and
  `EditorView::set_key_context_flag`; peek's way of merging its blocks with
  other hosts' (`peek.rs` `reserve`) and of syncing from `Pane::render`
  (`peek::sync`); `markdown_preview::DELAY` for the reparse; the tasks' trust
  toast shape and `workbench.trust_folder`; `toast::show`; the status bar's
  `set_item`/`remove_item`; `kiln_shell::trust::{decided, decisions,
  observe}`; `RunProcess`'s `on_app_quit` hook shape for the quit.
  Tests reuse `tests::{open_root, draw, toasts}` and the
  `user_config_hermetic` launcher pattern; their `until` has a 30 s deadline
  (terminal_tabs_tests' is 5 s, short for a Python start on a loaded gate).
- **Scope added (revision 3):** `crates/fe-gpui/src/element.rs` (host blocks
  now go before lens rows above the same row, so a cell's output sits after
  its cell and not between the next cell's header and marker) and
  `crates/fe-gpui/src/view/host.rs` (`EditorView::host_line_at`, for the
  clickable traceback rows). See the decision record.
- **Scope added (revision 4):** fe-gpui's default-keymap pins
  (`command_tests.rs` `table_is_the_only_binding_source`, `keymap_tests.rs`
  `default_keymap_matches_the_old_table`, `vim/tests.rs`
  `vim_layer_of_the_default_keymap`) list the two notebook bindings as
  fe-workbench's, as they do the chat's and peek's; and the generated user
  guide pages (`docs/user/src/reference/{settings,keyboard-shortcuts,
  commands}.md`, `cargo run -p fastedit --example gen_user_docs`), which
  fastedit's `user_docs_fresh` checks.
- **Key conflicts (C9).** `ctrl-enter` is `editor.insert_line_below` off
  macOS in `editor && !git_panel && (!vim.enabled || insert/replace)`; in a
  gated editor the notebook binding, later at the same depth, takes it.
  `shift-enter` has no editor binding (find bar: `find.previous`; chat
  composer: `editor.newline`, neither has the `notebook` flag). On macOS
  `ctrl-enter` is free and `cmd-enter` stays Insert Line Below / Accept All.
- **Not done here.** The status item and toasts' strings live in `lens.ftl`
  (`status.ftl`/`toast.ftl` weren't in scope). (Superseded by the review
  rounds below: the environment and the output rows' accessibility.)
- **Review round 1.** F1 (a nested untrusted folder), F2 (a cell run twice
  before its kernel is up), F3 (stop-on-error raced the kernel's queue; now
  the hub hands the kernel one cell at a time, by batch), F5 (output
  provenance until the run starts), F6 (the window's effective
  `lsp.python_environment`, via `Pane::reload_settings`), F7 (no advance or
  new cell when a run is refused) and F8 (status on every window) are
  fixed, each with a test in `notebook_tests.rs`
  (`kernels_take_the_windows_python_environment` for F6). F4 (output rows
  in AccessKit) is disputed: the spec says to match what block rows do and
  add no new a11y surface, and no host block row is in the editor's
  AccessKit text today; it wants fe-gpui `a11y_text.rs` work, a follow-up.
- **Review round 2.** F3 (a running run keeps its batch when its cell runs
  again or is deleted), F9 (a run asked for between a kernel's death and
  its events: `reap` drains the dead kernel's channel first) and F6 (the
  environment kept on the pane, whatever has rendered) are fixed with
  tests. F4 is now done rather than disputed: text block lines in view are
  Label nodes in fe-gpui's lens-target layer (`lens.rs`,
  `element/host_blocks.rs`, `view/lens_targets.rs`, tested in
  `lens_a11y_tests.rs` `a_hosts_text_block_lines_are_labels` and in the
  notebook tests); scope revision 5 added those four files.
- **Review round 3.** F9 (a run asked for while the kernel is ending:
  the next start waits for `Died`), F10 (`notebook.trust_folder` asks about
  the folder that blocks the run, a new command, pinned and in the
  regenerated docs), F11 (no merging of tint runs; ids with 24 bits for the
  block) and F12 (29 lines and the indicator: 30 rows) are fixed with tests
  (`outputs_keep_to_30_rows_and_each_tint_to_a_block` for F11 and F12).
- **Review round 4.** F13 (runs that waited through a death belong to the
  replacement kernel, and fail if it dies too) is fixed with a test in
  `untrusted_folder_and_untitled_buffer_do_not_run`; F14 by dropping the
  refusal toast's button, which acted on the active editor (the header's
  Trust item is bound to its file).
- **Review round 5.** F15: the file's own folder alone decides whether it
  runs, as its header shows; the kernel runs in the root only if that's
  trusted too, else in the file's folder. Tested with a trusted folder under
  an untrusted root in `untrusted_folder_and_untitled_buffer_do_not_run`.
- **Review round 6.** F16 (a kernel already running in a root made
  untrusted while a child folder stays trusted keeps taking runs) is
  excepted from C7 by the user's override in revision 6; T786 fixes it.
- **Review round 7** (after main changed `Kernel::start` to take the
  window's `ProcessHost`, now passed from `Workbench::hosts`). F16 is now
  fixed rather than excepted: a kernel runs only while its folder and its
  file's folder stay trusted, checked on every trust change and before each
  cell (`revoking_trust_stops_the_kernel`). F17: Run and Advance measures
  the last row instead of slicing the last byte (a multibyte last character
  in `shift_enter_runs_cell_and_advances`). F18: cells, anchors and outputs
  are kept by buffer, the kernel and queue by path
  (`two_windows_keep_their_own_cells`).
- **Review round 8.** F16: the trust revalidation checks the folders as
  resolved too (a symlinked folder revoked mid-batch, in
  `revoking_trust_stops_the_kernel`). F19: Clear All Outputs clears every
  document of the file (`two_windows_keep_their_own_cells`).
- **For the lead:** the visual check in the running app (headers, bands,
  the error tint, a click on a traceback row) is the human card's.
