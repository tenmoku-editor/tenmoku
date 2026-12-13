---
task_uid: "01m9eshs3pm8x70hscg7yrj6cd"
task: "T2471"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "extensions/plugins/ruff builds with build.zsh for wasm32-wasip2 on the Mac with pinned ruff crate versions; no .wasm is committed"
    required: true
    manual: false
  - id: "C2"
    text: "docs/decisions/\u003clane\u003e-ruff-wasm-spike.md records crate versions, build steps and fixes, component size (raw, gzipped) against MAX_ARCHIVE_BYTES, load time cold and cached, format and check latency for 100, 1,000 and 10,000-line files, instance memory, and numbered plugin-API gaps"
    required: true
    manual: false
  - id: "C3"
    text: "The plugin's format output and diagnostics equal native ruff format and ruff check of the same version on a sample project with default and configured rules, by a test in extensions/plugins/ruff/tests that skips when ruff isn't on PATH"
    required: true
    manual: false
  - id: "C4"
    text: "The doc has a short note on whether biome's crates look buildable the same way"
    required: true
    manual: false
---

# Spike: ruff format and check as a wasm32-wasip2 first-party plugin through the plugin formatting and diagnostics APIs, measuring size, load time, latency and parity with native ruff

# Spike: ruff format and check as a wasm32-wasip2 plugin

## Why

Part 3 of the ecosystem plan the user approved on 2026-12-10: ship toolchain-free formatters and linters
as wasm plugins through the existing plugin host, ruff (Python) and biome (JS/TS/JSON/CSS) first. The
design card for that plan needs facts this spike measures; it can start now and the design cites it if
it has landed.

Upstream has no WASI build: ruff publishes `ruff_wasm` (crates.io 0.17.x; npm
`@astral-sh/ruff-wasm-web|bundler|nodejs`), a wasm-bindgen API for wasm32-unknown-unknown, and its
crates (`ruff_python_formatter`, `ruff_linter`, `ruff_workspace`, …) are on crates.io. So the plugin is
ours to build: a component for `wasm32-wasip2` that depends on ruff's crates and speaks Tenmoku's plugin
API, not wasm-bindgen.

## What to build

A first-party plugin `extensions/plugins/ruff/`, laid out as `extensions/plugins/todos/` is (its own
`Cargo.toml` and `Cargo.lock`, `build.zsh`, `extension.toml`, `LICENSE`, `README.md`, `tests/`), that:

- registers itself as the formatter for `python` through the plugin formatting API
  (`crates/fe-plugin/src/formatting.rs`; host side `crates/fe-workbench/src/plugin_format.rs`, T1356),
  formatting with `ruff_python_formatter`;
- publishes `ruff check` results on the buffer through the diagnostics API
  (`crates/fe-plugin/src/diagnostics.rs`) on open and on change, debounced;
- reads the project's ruff settings (`pyproject.toml` `[tool.ruff]`, `ruff.toml`, `.ruff.toml`) through
  the narrowest capability that works (`fs.read:workspace`, as todos uses), or records why it can't.

**Do not commit the `.wasm`** (unlike todos): record its size instead. The plugin is not added to the
signed index, and nothing in the app changes.

## Measure and record

In `docs/decisions/<lane>-ruff-wasm-spike.md`:

- Pinned ruff crate versions, Rust toolchain, build command and build time; anything that didn't compile
  for wasip2 and the fix (features turned off, patches).
- Component size raw, gzipped and after `wasm-opt -Os` if used, against `fe_registry::plugins::MAX_ARCHIVE_BYTES`
  (64 MiB).
- Load time in the plugin host: first compile and with the compiled-module cache, on the Mac.
- Format latency for a 100-line, 1,000-line and 10,000-line Python file, and `check` latency for the
  same, against the plugin call deadline; memory held by the instance.
- Output parity: the plugin's format and diagnostics equal native `ruff format` / `ruff check` of the
  same version on a sample project (a few files, default and a configured rule set).
- What the plugin API lacked (config discovery, file paths, code actions for fixes, settings) as
  numbered findings the design card can turn into cards.
- Whether biome's crates (`biome_js_formatter`, `biome_service`, …) look buildable the same way: a short
  note from reading its workspace, not a build.

## Tests

`extensions/plugins/ruff/tests/` in the todos style: the format and diagnostics logic tested natively
(no wasm needed), plus the parity check above as a test that skips when native `ruff` isn't on `PATH`.

## Implementation notes

- The plugin is `extensions/plugins/ruff/`, laid out as todos is: its own `Cargo.toml` and
  `Cargo.lock`, `build.zsh` (todos' script with the component renamed), `.gitignore`, which
  also ignores `ruff.wasm`, todos' `LICENSE`, `README.md` and `tests/`. Ruff's crates are
  pinned with `=` to ruff 0.17.7's set.
- Reused rather than written: ruff's own CLI logic for one file (settings discovery,
  `lint_only` with the package root, `format_module_source`), followed from
  `ruff/src/resolve.rs` and `diagnostics.rs` `lint_stdin` so the output matches native ruff;
  the wit-bindgen setup and `#[path]` test style of todos; the host's engine, compile cache,
  WASI context and store limiter in the (uncommitted) measurement harness, as T1652's was.
- Review rounds 1–2: bulk checks go to a background job as todos' scan does
  (`extensions/plugins/todos/src/lib.rs`: `jobs::start`, `run-job` in the worker store,
  `job-finished` back), with the worker publishing diagnostics itself; exclusions use ruff's
  `match_any_exclusion`. The scheduling is host-free (`src/schedule.rs`) and tested natively
  (`tests/schedule.rs`); a workbench test of the job running in the host is follow-up work.
- The native tests (`tests/logic.rs`, `tests/parity.rs`, `tests/schedule.rs`) aren't declared from a workspace
  test as todos' are: they need ruff's crates, which the workspace doesn't depend on. They
  run with `cargo test --manifest-path extensions/plugins/ruff/Cargo.toml`; the parity test
  skips unless ruff 0.17.7 is on `PATH`.
- Measurements, findings G1–G12 and the biome note are in
  `docs/decisions/scg7yrj6cd-ruff-wasm-spike.md`; the harness source is its Appendix A.
