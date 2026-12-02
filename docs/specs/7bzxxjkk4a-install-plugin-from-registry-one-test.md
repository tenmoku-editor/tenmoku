---
task_uid: "01m8tftgz47ys3q27bzxxjkk4a"
task: "T792"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench exports, behind a test-support feature (not in release builds), what a fastedit test needs to open a Workbench window with an extensions dir and read its pending install prompt; nothing else becomes public"
    required: true
    manual: false
  - id: "C2"
    text: "plugin_registry_install::set can take a registry backed by a loopback Client, so a test drives the real hooks without the network; production callers are unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "One fastedit test runs 'Extensions: Install Plugin from Registry…' with the real registry hooks over the loopback fake registry, picks a listed plugin and reaches the install prompt for that id (review qhz3kc F2 of T735)"
    required: true
    manual: false
  - id: "C4"
    text: "The existing fe-workbench plugin_manage_tests and fastedit plugin_registry_install_tests pass on Linux; clippy (vet) is clean"
    required: true
    manual: false
---

# Install Plugin from Registry: one test runs the palette command through fastedit's real registry hooks over the loopback fake to the install prompt (follow-up of T735 review F2)

T735 (Mac T2080) review qhz3kc, F2 medium, carried after round 2: the command-to-prompt test runs with in-process registry hooks (crates/fe-workbench/src/plugin_manage_tests.rs), and fastedit's listing test covers the loopback fake separately, but no single test runs the command with fastedit's real hooks (crates/fastedit/src/plugin_registry_install.rs, `pub(crate) fn set` at :239) through the loopback fake to the install prompt.

Why it was split off: fe-workbench can't depend on fastedit, and fastedit's tests can't build a Workbench window, because the extensions dir, Launch and prompt inspection are pub(crate) in fe-workbench. That needs a small, feature-gated test-support export from fe-workbench (a window builder and a pending_prompt helper) and a loopback-parameterised `set`. Reuse the existing loopback fake registry from plugin_registry_install_tests.rs and the window/prompt helpers plugin_manage_tests.rs already uses, rather than writing new ones.

## Implementation notes

- Reused: `plugin_manage_tests.rs`'s `registry_window`, moved to
  `fe-workbench/src/test_support_window.rs`; the fake registry, signed index and
  plugin zip helpers of `plugin_registry_install_tests.rs`.
- No pending-prompt helper is exported: gpui's test-support
  `VisualTestContext::pending_prompt` is already public and reads the install
  prompt.
- Revision 2 added `extension_install.rs` (`set_extensions_dir` under
  `any(test, feature = "test-support")`) and `plugin_manage_tests.rs` (uses the
  moved `registry_window`) to the scope.
