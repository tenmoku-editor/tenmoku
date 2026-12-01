---
task_uid: "01m8qay4rpbn40yg5tg8kxgysv"
task: "T497"
rev: 1
type: "feature"
complexity: "l"
criteria:
  - id: "C1"
    text: "Test tests::session_children::start_debugging_starts_a_child_session passes (cargo nextest run -p fe-dap session_children), with supportsStartDebuggingRequest now true"
    required: true
    manual: false
  - id: "C2"
    text: "Test tests::debug_sessions::debug_show_session_switches_the_session_the_ui_follows passes (cargo nextest run -p fe-workbench debug_sessions): toolbar, run widget, Call Stack and console follow the chosen session"
    required: true
    manual: false
  - id: "C3"
    text: "Test tests::debug_sessions::stopping_a_parent_stops_its_children passes"
    required: true
    manual: false
  - id: "C4"
    text: "Every command this card adds has its rows in typed_command_ids_tests.rs and command_catalog_tests.rs, and cargo nextest run -p fe-workbench typed_command_ids command_catalog passes"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-workbench --test l10n passes (ui_text_is_in_the_catalogue, keys_used_here_exist), with this card's strings in crates/fe-workbench/l10n/en-US/debug.ftl"
    required: true
    manual: false
---

# Multiple debug sessions: startDebugging child sessions and a session switcher (debugger D23) (Mac T1866)

# Multiple debug sessions: startDebugging child sessions and a session switcher (debugger D23)

Source: `docs/decisions/r1b9dw3g0g-debugger.md` (the debugger record, approved with amendments 2026-11-13; §13 wins over §§1-12). Size **l**.

## What to build (§2 reverse requests; §9 "Later"; §13 "Scope", TypeScript, first after the MVP)

`startDebugging` child sessions in fe-dap, several concurrent sessions in the
workbench, and `debug.show_session` as a real switcher (the toolbar's session label
menu, §5). js-debug itself is D23b.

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

Design calls: `docs/decisions/5tg8kxgysv-multiple-debug-sessions.md`.

- **fe-dap.** `startDebugging` becomes `DapEvent::StartDebugging { options, reply }`
  (`ChildReply`); `supportsStartDebuggingRequest` is true. The child's options are
  the parent's with the child configuration as arguments; a TCP adapter's child
  connects to the parent's port through the existing `AdapterTransport::Port`. The
  `runInTerminal` reply plumbing was generalised (`replies`, `await_reply`) and
  serves both reverse requests rather than a second copy. fe-dap's catalogue is out
  of scope, so its three answers reuse existing keys (see the decision file).
- **Fake.** `Script::child` and `CHILD_TARGET`/`CHILD_NAME`: the fake's
  `startDebugging` names `__pendingTargetId`, and a fake launched with it follows
  the child script and asks for no child. `session_harness::start_beside` starts a
  child on the parent's launcher and clock (the existing `start` now calls it).
- **Workbench.** `Debugger` holds `sessions` plus a `focused` id; the existing
  accessors read the focused session, so the toolbar, run widget, gutter, hover and
  panels follow it unchanged. `DebuggerEvent` keeps its shape (out-of-scope
  `debug_runs.rs`, `debug_gutter.rs`, `debug_test.rs` match it exhaustively) and is
  told for the followed session only; the new `SessionsEvent` carries switches and
  other sessions' output. `session_resolved`'s launch code became
  `launch_session`, shared by the start and its children (`start_child`).
- **Reused:** the `Picker`/`PickerDelegate` session picker (now many rows) and
  `joined_label`; the run widget's `SessionMenu` (one more item, opening the same
  picker via `debug.show_session`); D8's test harness (`tests/debug_commands.rs`
  `trusted`/`Debug`) and `tests/debug_panel.rs` `panel`; the console's own append
  code, factored into `append_output` so put-away sessions' output uses it too.
- **No new command**, so C4's rows are unchanged; `debug.show_session` existed.
- **Follow-up candidate:** independent concurrent starts (two configurations at
  once) need `debug_runs.rs` to follow several runs; a start still replaces the
  window's session tree.
- **Review round 1** (F1–F4, see the decision file): `tests/debug_sessions.rs`
  has a test for each. Its `said` reader repeats `tests/debug_session.rs`'s
  (`Debug::said`, about line 395), which is private to that harness and file,
  out of this card's scope: a shared `said(window, cx)` in the tests' support
  would serve both. The fake's `Script::child` nests (a child's child follows
  the child's `child`), for the three-level test.
