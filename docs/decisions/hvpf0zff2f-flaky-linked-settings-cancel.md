# T846: flaky `editing_a_linked_settings_files_target_mid_turn_cancels_the_turn`

## Cause
The test required exactly one `SandboxLoosened` state. `std::fs::write`
truncates and then writes, and the settings watcher can report both halves.
Each recheck of a refused session tells the chat again, and an empty file is
refused too (`Unparsable`), so under load the chat was sometimes told twice.

The gate run (01m96zq9xh842meb6s1tmhnwxk) kept only the passing reruns' logs,
so the cause was confirmed by forcing the interleaving: writing `""`, waiting
for the state, then writing `not json` failed the old assertion with two
states (`EOF while parsing`, then `expected ident`). The new assertions pass
with that probe in place. The probe isn't committed.

## Fix (test code only, `crates/fe-workbench/src/acp_host_tests.rs`)
- Accept one or more states, all `SandboxLoosened`.
- Wait for the state as well as the turn's end: nothing orders the two.

## Evidence
One full pass of the integration tests ran alongside:

    cargo test -p fe-workbench --no-fail-fast --test '*'

From the start of its first test binary until it exited, the built lib test
binary ran this test back to back, a second apart:

    fe_workbench-<hash> --exact acp_host::tests::process::editing_a_linked_settings_files_target_mid_turn_cancels_the_turn

Result: 173 consecutive passes, 0 failures, on a 24-core machine at load
average 34 to 65. All 42 integration binaries ran.

Two of those binaries failed tests of their own, in files this change doesn't
touch: `--test l10n` (`keys_used_here_exist`, keys used in
`src/chat_onboarding.rs`) and `--test plugin_settings_problems`
(`plugin_settings_problem_in_config_problems_list`).
