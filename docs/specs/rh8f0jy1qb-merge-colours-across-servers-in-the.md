---
task_uid: "01m8hjcbk7kx9jnnrh8f0jy1qb"
task: "T472"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "`tests::lsp_colors_add_ons::auto_with_lead_colours_shows_only_merged_server_colours` and `tests::lsp_colors_add_ons::auto_without_lead_colours_overlays_add_on_on_built_in` pass; `never` and `always` tests in the same file pass"
    required: true
    manual: false
  - id: "C2"
    text: "`tests::lsp_colors_add_ons::scan_ending_after_start_shows_at_next_poll_with_no_edit` and `tests::lsp_colors_add_ons::watched_change_after_rest_shows_at_next_poll` pass on a manual clock"
    required: true
    manual: false
  - id: "C3"
    text: "`tests::lsp_colors_add_ons::hidden_buffer_is_not_polled` and `tests::lsp_colors_add_ons::equal_answer_does_not_repaint` pass"
    required: true
    manual: false
  - id: "C4"
    text: "The `server_of` alias is removed and no caller remains"
    required: true
    manual: false
---

# Merge colours across servers in the workbench, with per-server identities, presentations to the owner and the built-in overlay in auto (LSP add-ons W2, T1645)

# Merge colours across servers in the workbench, with per-server identities, presentations to the owner and the built-in overlay in auto (LSP add-ons W2, T1645)

Spec: §5 (colours, `colors` setting, polling), §6.2 (lsp_colors.rs row), §7 (Colours), §8 row W2. Only this card touches crates/fe-workbench/src/lsp_colors.rs.

Row: colours: per-server identities in `Slot`, the merged answer with owners, presentations to the owner, and `default_colors::source` taking "the lead answered" with the add-on overlay in `auto`. Colour slots of shown buffers are re-asked on `Notified` and polled every `repoll_ms`. Removes the `server_of` alias.

Test file: crates/fe-workbench/src/tests/lsp_colors_add_ons.rs (`auto` with and without lead colours, `never`, `always`, presentations to the owner, a scan ending long after start shows at the next poll, a watched-file change processed after `REST` shows at the next poll with the consumer unedited, hidden buffers not polled, equal answer doesn't repaint).

Read the design sections named above before starting. Do not widen --scope; if a file outside it is needed, stop and say so.

## Implementation notes

- `server_of` removed (C4). Its last callers were outside the card scope (hierarchy.rs and fe-lsp test files); the user approved widening to rename them to `lead_of`.
- Built-in scans keep each colour's end, so an add-on colour replaces the built-in ones it overlaps in `auto`.
- T441 F4/F5 (lsp.rs scheduler and rename gate) not touched: this card only adds two calls in lsp.rs.
- Review round 1: colour slots are only for buffers an active pane editor shows; each server's part is cached and asked again alone (`LspManager::document_colors_of`, added in fe-lsp document_color.rs, a further small widening); the workbench keeps the owned `ColorInformation`s and `color_presentations_at` sends a presentation to the owner.
