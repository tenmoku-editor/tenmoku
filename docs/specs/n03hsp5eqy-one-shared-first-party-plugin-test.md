---
task_uid: "01m95n92ty7spz79n03hsp5eqy"
task: "T834"
rev: 1
type: "refactor"
complexity: "s"
criteria:
  - id: "C1"
    text: "serially, plugin_dir, api, the install-grant-load-until-Running steps and the plugin-state wait loop have one implementation in crates/fe-workbench/tests/support/mod.rs, used by all three first_party_*.rs files, and none of the three defines its own"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-workbench --test first_party_blocks --test first_party_todos --test first_party_paths passes with every existing test name kept and none removed or ignored; clippy --all-targets is clean"
    required: true
    manual: false
---

# One shared first-party plugin test harness for the blocks, todos and paths tests (T1715 review F4) (Mac T2361)

Review follow-up: T1715 (first-party tenmoku.paths plugin) review F4 (low, nonblocking; the worker recorded the copies in Implementation notes because the shared home was out of scope).

The three first-party plugin test binaries in fe-workbench each carry their own copy of the same harness:

- `serially` (SERIAL lock, TENMOKU_STATE_DIR / TENMOKU_CONFIG_DIR): `crates/fe-workbench/tests/first_party_blocks.rs:81`, `first_party_todos.rs:62`, `first_party_paths.rs:55`
- `plugin_dir()`: blocks `:93`, todos `:73`, paths `:67`
- `api()` (the ExtensionApi manifests are checked against): blocks `:99`, todos `:79`, paths `:73`
- install, grant and load (copy the plugin's files into `extensions/<id>`, `GrantStore::new(state.join(GRANTS_FILE)).grant(..)`, `ExtensionSet::discover` + `set_plugin_extensions`, wait for `PluginState::Running`): blocks `:290-305` (`App::install`/`discover`), todos `:168-182`, paths `:175-190`
- the temp-dir / settings / ConfigService / `set_plugin_dirs` / `add_window_view` part of `app()`: blocks `:236`, todos `:116`, paths `:117`
- the plugin-state lookup and the draw-and-wait `until` loop: blocks `:419-455`, todos `:287-325`, paths `:206` (method on its `App`)

Move these into one shared module, `crates/fe-workbench/tests/support/mod.rs`, declared from each of the three files with `mod support;` (precedent: `crates/fe-remote-client/tests/common/mod.rs` and `crates/tenmoku-server/tests/common/mod.rs`, with `#![allow(dead_code, unreachable_pub)]` since each binary uses part of it). fe-workbench builds each `tests/*.rs` as its own binary (no `tests/it.rs`); do not change that here. Parameterize by plugin id and folder name, the list of files an install copies, the granted capabilities (each file keeps its own `asked()`), the user settings text, and a workspace fixture closure. What is plugin-specific stays in its file: blocks' registry-archive install (`archive`, `signed_index`, `install_from_registry`), todos' fixture project, paths' LSP-off settings, editor/menu/hint readers and view readers.

No behaviour change: every existing test keeps its name, its assertions' meaning and its timeouts. Do not touch other fe-workbench test files that have their own `serially` (a11y_*, grammar_prompt*, etc.); they do not install plugins. `first_party_cargo.rs` (T1713) does not exist yet and is out of scope; T1713 should use the shared module when it lands.

## Implementation notes

- New `crates/fe-workbench/tests/support/mod.rs` holds `serially`, `plugin_dir`, `api`, `plugin_state`, `until`, `Plugin` (copy files, grant, load, wait until running, install), `env` (dirs, settings, ConfigService, set_plugin_dirs) and `window`. The three first_party_*.rs files declare `mod support;` and keep only plugin-specific parts.
- paths keeps its own drawing `until`/`until_asking` for non-plugin-state waits (file open, completions); only its plugin-running wait uses the shared one.
