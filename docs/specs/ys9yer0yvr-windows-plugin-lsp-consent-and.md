---
task_uid: "01m8jxt32adb1p7qys9yer0yvr"
task: "T783"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "lsp_two_roots_same_server_reach_the_right_session, plugin_bridge::plugin_lsp::plugin_lsp_tests::a_plugins_lsp_request_reaches_the_fake_servers_session, lsp_consent_package_tests::a_changed_module_asks_again_and_the_old_spec_keeps_running, lsp_consent_tests::a_later_session_runs_the_granted_only_while_its_script_is_as_granted and extensions_picker::locale_tests::extension_text_follows_a_change_of_language build their roots and commands in the host's form and pass on GH CI windows Test on a ci/T\u003cn\u003e-windows draft PR (manual)"
    required: true
    manual: false
  - id: "C2"
    text: "lsp_consent_package_tests.rs compares the same-session handed command with server.spec.command, as lsp_consent_tests.rs does for a same-session hand; a hand of the granted invocation (a later session) is compared with tests::rooted(command)"
    required: true
    manual: false
  - id: "C3"
    text: "macOS and Linux runs unchanged; tests only (in extensions_picker.rs only its locale_tests module changes)"
    required: true
    manual: false
---

# Windows: plugin LSP, consent and extensions-picker tests use POSIX paths (/b, /no/such/root, /usr/bin/node, /opt/zls) (Mac T2086)

# Windows: plugin LSP, consent and extensions-picker tests use POSIX paths (/b, /no/such/root, /usr/bin/node, /opt/zls) (Mac T2086)

GH CI windows Test (pr15 run, 2026-11-29, and T1976 r4 before it) fails five fe-workbench/fe-plugin tests that build POSIX paths. On Windows a guest path must start `/<letter>:` (kiln-plugin `paths::to_host`), and a rooted command like `/usr/bin/node` runs on the current drive (`fe_lsp::LoginPath::resolve`; `crate::tests::rooted` in crates/fe-workbench/src/tests/mod.rs:7 gives that form):

- fe-plugin::lsp `lsp_two_roots_same_server_reach_the_right_session` (crates/fe-plugin/tests/lsp.rs:181). `Target::Root("/b")` goes through `paths::to_host(&root, Rules::HOST)` (crates/fe-plugin/src/lsp.rs:337), which under Windows rules answers InvalidArgument ("no drive"), not the `/b` session. Fix: give the fake `Sessions`' roots (`Sessions::new`, `Sessions::root`) and the test's `Target::Root`s the host's forms through one helper: the guest path `/C:/b` with host path `C:\b` off unix, and `/b` on unix. The same goes for the missing root `/c`, the no-fs `/a`, and the expected `{"root":…}` answers. The relative `a` stays as it is.
- `plugin_bridge::plugin_lsp::plugin_lsp_tests::a_plugins_lsp_request_reaches_the_fake_servers_session` (crates/fe-workbench/src/plugin_lsp_tests.rs:111). `Target::Root("/no/such/root")` (:184) is InvalidArgument on Windows, not NotFound. Fix: build that root no window has as a guest path with `paths::root(&<a folder of the test's that no window has>, paths::Rules::HOST)`, as the test already does for `s.root`.
- `lsp_consent_package_tests::a_changed_module_asks_again_and_the_old_spec_keeps_running` (crates/fe-workbench/src/lsp_consent_package_tests.rs:158). In the same session, the spec handed before the module changed is handed again whole (`state.handed`, crates/fe-workbench/src/lsp_consent.rs:1053), and that is `server.spec` with its command as written. The test compares it with `rooted(&server.spec.command)` (:182), which is `C:\usr\bin\node` on Windows. Fix: compare with `server.spec.command`, as lsp_consent_tests.rs does for a same-session hand (`handed(cx) == [server(&extension).spec]`).
- `lsp_consent_tests::a_later_session_runs_the_granted_only_while_its_script_is_as_granted` (crates/fe-workbench/src/lsp_consent_tests.rs:363). In the `last` session the granted invocation runs (`granted_spec`, lsp_consent.rs:986), and its command is the one resolved at the grant, rooted on Windows. The test compares it with `granted.spec` (:400). Fix: expect the rooted command there, as the `later` check above it does (`rooted(&granted.spec.command)`, :388).
- `extensions_picker::locale_tests::extension_text_follows_a_change_of_language` (crates/fe-workbench/src/extensions_picker.rs:847). The pending server's detail shows the invocation's rooted command, so "zls: /opt/zls (pending)" and "⟦zls: /opt/zls péñdíñg⟧" don't match on Windows. Fix: build both expected parts from `crate::tests::rooted("/opt/zls").display()`, as extensions_picker_disable_tests.rs:373 does.

Test-only: no product code changes (in extensions_picker.rs only its locale_tests module changes). macOS and Linux runs are unchanged: on unix every helper gives the paths the tests use today.

## Tests

- The five tests pass on GH CI windows Test, run on a ci/T<n>-windows draft PR (manual), and pass on the gate.
- Criteria-file names: `lsp_two_roots_same_server_reach_the_right_session` (bare, unique; or `fe-plugin::lsp.lsp_two_roots_same_server_reach_the_right_session`), `plugin_bridge::plugin_lsp::plugin_lsp_tests::a_plugins_lsp_request_reaches_the_fake_servers_session`, `lsp_consent_package_tests::a_changed_module_asks_again_and_the_old_spec_keeps_running`, `lsp_consent_tests::a_later_session_runs_the_granted_only_while_its_script_is_as_granted`, `extensions_picker::locale_tests::extension_text_follows_a_change_of_language`.

## Helium reconstruction (lead, 11-29)

The visible words are the Mac's. Helium completed the end of the title after "/opt…", the scope list (from the five tests' files), C1's and C2's tails, each list line's tail (path, cause and fix), the end of the opening line, the end of the "Test-only" line, and the Tests section. Checked at helium main 80ceac79c: each test's POSIX literal fails the Windows rule named above. C2's same-session-hand claim agrees with `state.handed` in lsp_consent.rs. **Scope overlap:** crates/fe-workbench/src/lsp_consent_tests.rs is in the scope and test-support paths of T717 (blocked).

## Implementation notes

- Reused `crate::tests::rooted` (crates/fe-workbench/src/tests/mod.rs:7) for the rooted command forms in `lsp_consent_tests.rs` and the picker's `locale_tests`, and `kiln_plugin::paths::root` for the root no window has in `plugin_lsp_tests.rs`.
- `crates/fe-plugin/tests/lsp.rs` gains `host_root` (the guest and host forms of a fake root) and `answer_from` (the fake's answer); the file's other tests share the fake `Sessions`, so their expected answers use them too.
- `lsp_consent_package_tests.rs` no longer imports `rooted`: its one use compared a same-session hand.
- On Linux the five tests pass locally. Windows (and the macOS run of C3) need the CI draft PR.
