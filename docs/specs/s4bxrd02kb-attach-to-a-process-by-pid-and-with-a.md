---
task_uid: "01m8qay4m8y1c3e5s4bxrd02kb"
task: "T496"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Test tests::debug_attach::an_attach_configuration_starts_against_the_fake passes (cargo nextest run -p fe-workbench debug_attach), by pid"
    required: true
    manual: false
  - id: "C2"
    text: "Test tests::debug_attach::the_picker_lists_the_users_processes passes, for pid = \"pick\" and launch.json's ${command:pickProcess}"
    required: true
    manual: false
  - id: "C3"
    text: "Test tests::debug_attach::an_attach_refused_by_ptrace_names_ptrace_scope passes (scope 1 forbids attaching to an unrelated pid)"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p fe-workbench --test l10n passes (ui_text_is_in_the_catalogue, keys_used_here_exist), with this card's strings in crates/fe-workbench/l10n/en-US/debug.ftl"
    required: true
    manual: false
---

# Attach to a process by pid and with a process picker (debugger D20) (Mac T1864)

# Attach to a process by pid and with a process picker (debugger D20)

Source: `docs/decisions/r1b9dw3g0g-debugger.md` (the debugger record, approved with amendments 2026-11-13; §13 wins over §§1-12). Size **m**.

## What to build (§4 attach; §10 ptrace; §11 D20)

`request = "attach"` by `pid`, then `pid = "pick"` with a process picker, and
`${command:pickProcess}` from `launch.json`; the ptrace toast for attach under
`ptrace_scope = 1`. Remote attach (host and port, path mapping) is later.

## Conventions for every debugger card (§13)

- **Strings.** Every user-visible string goes through the catalogue
  (`docs/decisions/xte5e7hqsw-i18n-design.md` §§ 4-5): `tr!` / `text!`, whole
  messages, plural selectors for counts. Workbench keys are `workbench-debug-…` in
  `crates/fe-workbench/l10n/en-US/debug.ftl` (the first card that needs the file
  adds it to `resources!` in `src/l10n.rs`); fe-dap's are in
  `crates/fe-dap/l10n/en-US/debug.ftl`; fe-gpui's in `crates/fe-gpui/l10n/en-US/debug.ftl`.
  A new command's title is the key `command-<id>` in the same file. Tooltips and
  accessible names count. Tests build expected text through the catalogue.
- **Accessibility.** Every control this card adds has an accessible name (an
  icon-only button names itself), and session changes are announced through
  `kiln_ui::a11y::announce` ("Stopped at line N", "Running", "Session ended").
- **Tests.** New tests go in new files, following today's placement:
  `src/tests/<name>.rs` declared from `src/tests/mod.rs` (ids `tests::<name>::<test>`),
  or an integration test under `tests/` for public API (ids bare, no binary prefix).
- **Design calls** go in your decision file `docs/decisions/<lane>-*.md` (exempt
  from scope). Where §13 and §§1-12 of the record disagree, §13 wins.

Platform: **Linux-OK** (headless tests only; no screenshot goldens move).

## Implementation notes

- The design calls are in `docs/decisions/s4bxrd02kb-debug-attach.md`.
- **Reused:**
  - `debug_session/picker.rs`'s `ConfigPicker` was the model for
    `process_picker.rs`'s delegate. It uses the same kiln-shell `Picker`,
    `toolbar_picker::subsequence`, `fe_ui::char_ranges` and
    `HighlightedLabel`, and `joined_label` for row names.
  - The picker is shown with `window.defer`, as `ArgsPrompt` in
    `debug_session/commands.rs` hands over to the configuration picker.
  - The launch refusal's ptrace scope seam (`DebugHost::ptrace_scope`) and
    `launch::refusal` are reused. `attach_refusal` adds only the attach rule
    and falls back to `refusal`.
  - The tests reuse `tests/debug_commands.rs`'s harness (`trusted`, `start`,
    `fake`, `requests`, `toasts`) and set the ptrace scope by cloning the
    `DebugHost` global. They add no harness of their own.
- **Out of scope, but needed:** `crates/fe-workbench/src/tests/launch_defs.rs`.
  - Two of its tests pinned D4's "attach isn't supported yet":
    `an_unknown_key_is_reported_and_the_entry_kept` and
    `an_attach_entry_is_listed_and_cannot_start`. They also matched the unit
    `Request::Attach`, so the lib test binary didn't compile.
  - The first now expects the remote-attach reason, since its entry has
    `host` and `port`.
  - The second is replaced by `an_attach_entry_starts_by_its_pid_or_a_pick`,
    which reuses that file's `FakeFiles` helpers.
