---
task_uid: "01m71szs5eyps8ps3a6zbn1dfg"
task: "T1711"
rev: 5
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Locations (the goto family, references), document and workspace symbols, code actions with resolve, and inlay hints with `resolve-inlay-hint` are served by plugin providers under their T1645 merge rows; workspace symbols are asked per root."
    required: true
    manual: false
  - id: "C2"
    text: "Code-action edits are dropped without `buffer.write`; resolved actions may not gain edits beyond the first answer without it."
    required: true
    manual: false
  - id: "C3"
    text: "New tests in crates/fe-plugin/tests/language_more.rs: `inlay_hint_resolved_by_owner_never_after_reload`, `workspace_symbols_two_roots_searched_separately`, `code_action_edits_dropped_without_buffer_write`, `locations_outside_open_roots_are_dropped`."
    required: true
    manual: false
  - id: "C4"
    text: "Result counts and sizes are host-capped per request."
    required: true
    manual: false
---

# Language features II: locations, symbols, code actions, inlay hints from plugins (A2, 4.1)

# Language features II: locations, symbols, code actions, inlay hints from plugins (A2, 4.1)

Draft id A2 of the plugins stage 3 plan (docs/decisions/dqsjfernkt-plugins-stage-3.md, section 6). The design is approved by the user (2026-11-09); questions Q1 to Q7 follow the design's proposals.

Section 4.1 second half. Code actions that edit files not open are out of scope (section 7).

Read the design sections named above before starting. Do not widen --scope; if a file outside it is needed, stop and say so.

## Rev 5 (lead, 12-02): review 7e882w F13 and F14

- **F13:** plugin-only code actions and locations get the lightbulb and the editor
  menu entries. Put `Option<ExternalIdentity>` (code actions) into `lsp_lightbulb`'s
  `Wanted`, so its equality keeps driving invalidation and the check when an answer
  lands; the editor menu also accepts `external_provides_for` for definition,
  implementation, references and code actions. Rename and formatting unchanged.
  Files: `crates/fe-workbench/src/lsp_lightbulb.rs`, `lsp_lightbulb_tests.rs`,
  `editor_menu.rs`, `editor_menu/code_actions.rs`, `tests/editor_menu.rs`.
- **F14:** the fe-gpui fix, keeping the approved design (resolve may change a
  hint's label). When a resolved hint's label changed, drop that id's cached
  spaces and its bounds, and notify. Rendered test: short -> long label, with and
  without a tooltip. Files: `crates/fe-gpui/src/inlay_hints.rs`,
  `crates/fe-gpui/src/view/inlay_hints_tests.rs`.

## Implementation notes

- **WIT** (`crates/fe-plugin/wit/language.wit`): the features flags gain the goto family,
  references, document and workspace symbols, code actions and inlay hints; `language` gains
  `position`, `location`, `location-kind`, `symbol-kind`, `symbol`, `workspace-symbol`,
  `code-action`, `hint-kind` and `inlay-hint` as the design sketches them; `language-handler`
  gains `locations`, `document-symbols`, `workspace-symbols`, `code-actions`,
  `resolve-code-action`, `inlay-hints` and `resolve-inlay-hint`.
- **Deviation: no `resolves-code-actions` / `resolves-inlay-hints` on `provider`.** Adding a
  field to the `provider` record breaks the `Provider` struct literal in
  `crates/fe-plugin/tests/language.rs`, which is outside this card's scope. The signal is per
  item instead: an action (answered with no edits, not disabled) or hint the plugin answers with
  `data` is resolved by its owner; one without is final, and a final action is deduped as T1645
  says. The plugin controls both either way. If the lead prefers the provider flags, a follow-up
  adds the two fields and the one-line literal change in `tests/language.rs`.
- **fe-plugin** (`language.rs`), reusing T1710's machinery: the same `Owner`/load generation,
  `Queued` tickets taken synchronously when fe-lsp makes the request, `Wanted` re-checked after
  the plugin handle lock and on the plugin's thread, ownership re-checked after the reply,
  cancel-on-drop. New: `Languages::{locations, document_symbols, workspace_symbols,
  code_actions, resolve_code_action, run_action_command, inlay_hints, resolve_inlay_hint,
  providers_of, queue_in}`, `Roots`, `Located`, `Found`, `Action`, `Hint`. Slots are keyed by a
  scope too (`queue_in`), so workspace-symbol requests at two roots never replace each other.
  `run_command` now shares `run_owned` with `run_action_command`. Paths go through kiln's
  `paths::to_host_within` / `root_to_guest` (the root-context rule); no new path code.
- **Caps (C4)**: 1,000 locations, 10,000 document symbols, 1,000 workspace symbols, 100
  actions (10,000 edits and 1 MiB each), 2,000 hints, 64 KiB per location/symbol/hint, 4 MiB
  per answer, through one `capped` helper; each logged once per load.
- **Roots**: locations are kept inside the roots open in any window (`plugin_host::open_roots`,
  now `pub(crate)`, read on the main thread by the new `Bridge::plugin_roots`). Workspace
  symbols are asked once per root (each `LspNavigation` asks its own root), kept inside that
  root, and, without an `fs` grant, asked only for the active window's root.
- **fe-lsp**: `external.rs` gains `LocationKind`, `ExternalLocation`, `ExternalSymbol`,
  `ExternalAction`, `ExternalHint`, the new `ExternalSource` methods (defaulted, so a source
  implements what it serves), and `ExternalSources::{root_sources, provides}`. `manager.rs`
  gains `external_root_sources`, `external_provides`, `external_asks` (the `within` wait every
  merge site shares) and `document_path`. Merges: `navigation.rs` (goto family and references
  after the servers, deduped by file and range; workspace symbols per root; a language a
  source serves is ready), `document_symbol.rs` (provider row: sources only when no server
  provides, a server with unknown capabilities counting as providing), `code_action.rs` (after
  the servers, final ones deduped, resolve and command at the source; edits as
  `EditTarget::Open` of the request's buffer and version), `inlay_hint.rs` (merged by offset,
  servers first at one offset, resolve at the source). `document_symbol::outline_kind` is now
  `pub` for the workbench's mapping.
- **Reuse / follow-ups**:
  - `external::Sourced` (compare a source by identity) duplicates `completion.rs:154`
    `ExternalOwner`. `completion.rs` was outside this card's scope; a follow-up should switch
    `ExternalOwner` to `Sourced`.
  - The test fixture `Merged` in `crates/fe-lsp/src/tests/add_ons/language_more.rs` repeats the
    shape of `Merged` in `crates/fe-lsp/src/tests/add_ons/merge_lists.rs:58` (fixture,
    manager behind a mutex, `LspNavigation`). That file was outside scope; a follow-up could
    move one `Merged` into `tests/add_ons.rs` and parameterise its capabilities.
  - `world.wit`'s comment on `language-editor-extension` still names only completions, hovers
    and signature help (outside scope).
- **Not done here** (outside scope): applying a plugin action's edits under the plugin's own
  origin (the workbench applies them as any code action's), and an edit-carrying inlay hint
  (the design's `inlay-hint` record has no edits; hints from plugins have none).
- **Tests**: `crates/fe-plugin/tests/language_more.rs` (the four in C3, plus hint and symbol
  admission and the caps), `crates/fe-lsp/src/tests/add_ons/language_more.rs` (each merge row
  with a fake source beside fake servers), and three in `plugin_language_tests.rs` through the
  workbench's real manager (definitions inside the open root, actions without `buffer.write`
  run by the plugin, a hint resolved by its load only).
- **Round 2 (review 90rm7n)**:
  - F2: a plugin's location is kept only if its path, links resolved as far as it exists
    (`kiln_core::path_util::canonical_existing_prefix`), is inside an open root (for workspace
    symbols, the root searched), resolved too; checked in the workbench
    (`plugin_language::located`) before fe-lsp reads anything. A link swapped between that
    check and fe-lsp's read is not covered.
  - F3: `ExternalSource::is_current`; `code_action_edits` and `resolve_code_action` refuse
    (`ServerDown`) an external action once the load that offered it has ended, final or
    resolved, so a reload (with or without `buffer.write`) never applies the old load's edits.
    The workbench takes edits through `code_action_edits` when it applies an action.
  - F4: `external_asks` answers `Err(Timeout)` / `Err(ServerDown)`, never an empty list, so a
    source that gives nothing is a failed part in every merge: navigation falls through, an
    empty server answer isn't final, and code actions, hints and document symbols fail when
    nothing answered.
  - F5: the workbench reads the files open in an editor (`Bridge::plugin_open`, with the
    roots, one main-thread trip) and each plugin location carries its file's open buffer
    (`ExternalLocation::open`), decoded in before the disk: modified and never-saved files.
  - F6: readiness counts every location kind a source provides.
- **Round 3 (rev 3)**:
  - F1: the editor's gates ask a buffer's plugins too. `lsp_code_actioner` (lsp.rs) gives an
    actioner when the buffer is served or an external source provides code actions;
    `sync_symbols` (lsp_symbols.rs) keys a buffer no server provides symbols for by
    `Session::External(manager generation, external generation)`; `sync_inlay_hints`
    (lsp_inlay_hints.rs) asks while served or an external source provides hints, and an
    `external` generation in the slot asks again (and drops the old hints) when it changes.
    New: `LspManager::{external_provides_for, external_generation}`,
    `ExternalSources::generation` (default 0), and `Languages::generation`, counting provider
    changes (a load, register, unregister or unload). `is_served` and `served_identities`
    are unchanged. Tests: `plugin_outline_without_a_server`,
    `plugin_hints_and_actions_without_a_server` (a markdown file no server is configured for).
  - F7 (plugin edits as one undo step under the plugin's origin) moved to follow-up T2350,
    which depends on this card.
- **Round 4 (review xnkwed)**:
  - F10: `LspManager::external_identity` (the sources' generation, and the routed document's
    opening by the manager's count) replaces `external_generation` in the symbols' and hints'
    keys: a language change closes and reopens the document, so it is another identity. A hint
    answer is checked against it when it lands, as a symbol answer is against its session.
  - F11: `fe_lsp::document_symbol::nest`, factored out of `flat`, puts a provider's symbols in
    source order, nested by their ranges (what `OutlineItem::parent` says); fe-plugin drops a
    symbol not inside its declared parent. `language.wit` says so. A declared sibling inside
    another's range is therefore shown under it.
  - F12: a location's file is matched to the open files by resolved path, and given by the path
    it is open at.
  - F8 and F9 (`completion.rs:154`, `tests/add_ons/merge_lists.rs:58`) still need a scope
    addition or a follow-up from the lead.
- **Round 5 (rev 4)**: the two copies noted above are gone.
  - F8: `completion.rs` uses `external::Sourced`; `ExternalOwner` is removed.
  - F9: one `Merged` fixture, in `tests/add_ons.rs`, takes each server's capabilities;
    `merge_lists.rs` and `language_more.rs` both use it, with its `definitions` and `references`.
- **Round 6 (rev 5, review 7e882w)**:
  - F13: the lightbulb's `Wanted` holds the plugins' `ExternalIdentity` for code actions, so a
    plugin loading, reloading or unloading hides the glyph and asks again, and an answer asked of
    other providers is dropped. The editor menu's definition, implementation, references and Code
    Actions… items also show, enabled, where a plugin provides them. Rename and formatting are
    unchanged.
  - F14: a hint resolved to another label is measured again: its cached spaces and the painted
    bounds go, and the editor is notified.
  - Tests reuse `plugin_language_tests::notes` (shared through `plugin_host`), `lsp_lightbulb_tests`'
    and `tests/editor_menu.rs`' helpers.
