---
task_uid: "01m9ejrpxt82xccv4mwap2swpw"
task: "T2465"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "Implementation notes name where the outline row came from without a document-symbols call, with the evidence (a loop run under load)"
    required: true
    manual: false
  - id: "C2"
    text: "plugin_outline_without_a_server waits for the plugin's answer itself, and each wait and assert has a message"
    required: true
    manual: false
  - id: "C3"
    text: "The test passes 200 consecutive runs under load, the count recorded in Implementation notes"
    required: true
    manual: false
---

# Flake: fe-workbench plugin_language_tests::plugin_outline_without_a_server sees the outline row before the plugin's document-symbols call is recorded (stack 307 gate)

Stack 307's macOS gate (main e32dac6b7 + 13 host picks, none touching plugin_language) failed one test under full-suite load:
`fe-workbench plugin_host::plugin_language::plugin_language_tests::plugin_outline_without_a_server`
panicked at crates/fe-workbench/src/plugin_language_tests.rs:1052, `assertion failed: lock(&plugin).calls.contains(&"document-symbols".to_owned())`
(log ~/.local/share/fastedit-lead/gate-stack-307.test.log:10213). It passed 5 of 5 runs alone.

So the `s.until` saw the outline panel show `[(0, "Notes")]` while the fake plugin had not recorded a `document-symbols` call: under load the rows came from somewhere other than the plugin's answer (an earlier source, a cached outline, or the call recorded after the rows were published).

Do: find where the "Notes" row comes from when the plugin hasn't been called, reproduce under load (run the test in a loop while a build runs), and fix the test so it waits for the plugin's answer specifically (e.g. wait until the call is recorded, then the rows), with an assert message. If the cause is production code (the outline publishes rows that didn't come from the plugin), block with `rgt task block --note` and the evidence; the lead will retype it as a bugfix.

## Implementation notes

**Where the row came from (C1).** Tree-sitter's markdown outline. `NOTES_TEXT` starts
`# Notes`, so the panel shows `(0, "Notes")` from the heading until a served outline
replaces it (`OutlinePanel::current`, `outline_panel.rs`), and the fake plugin's symbol had
the same name. The plugin is asked from a thread of its own (`off_thread`,
`plugin_language.rs`), so the `until` could pass before that thread reached the plugin.
This is the intended fallback, not a production bug.

Evidence:
- The unchanged test, 200 runs with 2 busy loops per core (load average about 110): 200
  passed. Load alone did not reproduce it here.
- The same race forced with a temporary 1.5 s sleep in `off_thread` before the call: the
  unchanged test failed at `plugin_language_tests.rs:1052`, the stack 307 gate's assertion.
  With the fix it passed with the sleep still in. The sleep was then removed.

**Fix (C2).** The plugin's symbol in `notes()` is now `NOTES_SYMBOL`, unlike the heading, so
the wait can only be met by the plugin's answer.

**Under load (C3).** The fixed test passed 200 of 200 consecutive runs with 2 busy loops
per core (load average up to 165).

Reused: the existing `Lsp::until` wait and the `notes()` fixture.
