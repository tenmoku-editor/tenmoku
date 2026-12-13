# Ruff as a wasm32-wasip2 plugin: spike

Card T2471 (lane `scg7yrj6cd`), 2026-12-11. Plugin: `extensions/plugins/ruff/`. Part 3 of
the ecosystem plan the user approved on 2026-12-10 (formatters and linters as wasm plugins
through the existing plugin host, ruff and biome first). This records what the design card
for that plan needs; it changes nothing in the app and adds nothing to the signed index.

## Summary

- **It builds, unpatched.** Ruff's crates from crates.io (ruff 0.17.7) compile for
  `wasm32-wasip2` with no patch and no feature turned off: only `ruff_python_parser`'s
  `stacker` feature, which `ruff_wasm` turns on, is left off (see *Build*).
- **Fast enough.** Formatting a 10,000-line file takes 23–38 ms in the plugin, and checking
  it 23–33 ms, against the 100 ms call deadline. Instance memory stays at 15 MiB for it,
  against the 64 MiB limit. A 1,000-line file takes about 2 ms.
- **Same output as native ruff.** On two sample projects, default and configured (rules,
  per-file ignores, format options, an `extend`ing `ruff.toml`), the plugin's format output and
  diagnostics, fixes included, equal `ruff format` and `ruff check` 0.17.7
  (`tests/parity.rs`).
- **Heavy to load.** The component is 9.2 MB (2.9 MB gzipped): its first compile takes
  **6–10 s** on this machine under load, and every later launch deserializes a 20 MB cache
  entry in **0.13–0.35 s**, holding about 85 MB resident. That, not the calls, is the cost to
  design around (G7).
- **Gaps.** Twelve numbered findings below (G1–G12): no timer to debounce with, settings
  outside the open folders unreadable, no fixes without a language provider, a stack
  overflow on deeply nested code unloads the plugin, licences outside the allowlist, and the
  host's 16 MiB read limit close for a bigger formatter.
- **Biome** looks buildable the same way for its formatters, which are on crates.io; its
  linter and its `biome_service` workspace aren't, so a biome plugin would take a git
  dependency on a pinned biome commit (*Biome*).

## Build

**Pinned versions** (`extensions/plugins/ruff/Cargo.toml`, `=` requirements, and its own
`Cargo.lock`, 279 packages):

| Crate | Version |
|---|---|
| `ruff_linter` | 0.17.7 (ruff's own version, published 2026-12-10 with `ruff_wasm` 0.17.7) |
| `ruff_formatter`, `ruff_python_ast`, `ruff_python_codegen`, `ruff_python_formatter`, `ruff_python_index`, `ruff_python_parser`, `ruff_python_trivia`, `ruff_source_file`, `ruff_text_size`, `ruff_workspace` | 0.0.24 (the component crates' own numbering; the set `ruff_wasm` 0.17.7 names) |
| pulled in by them | `ruff_db` 0.0.24, `ruff_graph` 0.0.24, `ty_module_resolver` 0.0.24, `salsa` 0.28.7, `libcst` 1.9.0, `regex` 1.13.2, `toml` 0.9.12 and 1.2.3 |
| `wit-bindgen` | 0.57.1, as the other first-party plugins |
| `serde`, `serde_json` | 1 |

Bump them together, to the versions one `ruff_wasm` release names; `tests/parity.rs` then
wants that `ruff` on `PATH`.

**Toolchain.** Rust 1.98.1 (the repo's `rust-toolchain.toml`), target `wasm32-wasip2`. Host
side: wasmtime 48.0.11 and wasmtime-wasi 48.0.11 (the workspace's).

**Command.** `extensions/plugins/ruff/build.zsh`, laid out as todos': `cargo build --target
wasm32-wasip2 --release --locked`, then the component copied to `ruff.wasm`, which
`.gitignore` keeps out of the repository. Release profile as the other plugins: `opt-level =
"s"`, fat LTO, one codegen unit, `strip`, `panic = "abort"`.

**Build time** on an Apple M3 Max (14 cores, 36 GiB) with the load average at 13–35 from
other lanes: a clean build (251 crates, a fresh `target` and `build-dir`) **2m58s** (390 s of CPU); a rebuild after an edit to the plugin about
2 min (2m03s–2m18s), nearly all of it the LTO link of one 9 MB component.

**What didn't compile, and the fixes.** Nothing failed. Ruff's crates already guard what
wasm lacks (`ruff_workspace` skips `~/.config/ruff` under `cfg(target_arch = "wasm32")`), and
what they read (settings files, `__init__.py` for package roots) goes through `std::fs`,
which wasip2 serves from the plugin's preopened folders. One difference from `ruff_wasm`:

- **`stacker` is off.** `ruff_wasm` enables `ruff_python_parser`'s `stacker` feature. On
  wasm32, `stacker` can only move the linear-memory shadow stack (it allocates one through
  `psm`); the limit that trips is wasmtime's own call stack (G8), which it can't grow. Left
  off, not tried.

The plugin itself, `src/lib.rs` and `src/ruff_core.rs` (about 450 lines), follows ruff's
own CLI for one file (`ruff/src/resolve.rs` and `diagnostics.rs` `lint_stdin`, ruff 0.17.7):
the closest `.ruff.toml`, `ruff.toml` or `pyproject.toml` with `[tool.ruff]` up from the
buffer's path, its `extend`s merged, else ruff's defaults with `target-version` from the
closest `requires-python`; `lint_only` with the package root `detect_package_root` finds;
`format_module_source` with the formatter settings for the path. Its manifest asks for
`commands`, `buffer.read`, `buffer.write`, `decorations` and `fs.read:workspace`, which is
the narrowest set that works: the formatting API needs the first three, diagnostics need
`decorations`, and the settings files are read through the workspace preopens.

## Size

| | Bytes | |
|---|---|---|
| `ruff.wasm`, raw | **9,184,778** (8.76 MiB) | 14% of `fe_registry::plugins::MAX_ARCHIVE_BYTES` (64 MiB); 55% of the host's `kiln_plugin::limits::MAX_READ_BYTES` (16 MiB), which a component must fit to load at all (G11) |
| gzip -9 | **3,045,839** (2.90 MiB) | 4.5% of `MAX_ARCHIVE_BYTES`: the registry archive (`.tar.gz` of it, the manifest, LICENSE and README) is this plus a few KiB |
| gzip -6 | 3,060,880 | |
| compiled-component cache entry | 20,688,832 (19.7 MiB) | on disk, per wasmtime version |

`wasm-opt -Os` wasn't used: Binaryen isn't installed here, and it works on core modules,
so it would have to run on the module before `wit-component` makes it a component. The
release profile already optimises for size.

## Load time in the plugin host

Measured with the host's own engine (`kiln_plugin::engine::PluginEngine::shared()`, the one
the workbench compiles plugins on) and its compile cache (`kiln_plugin::cache::ComponentCache`,
what `HostedPlugin::load` goes through), in a release build. The harness is temporary, not
committed; its source is Appendix A. The load average was 13–28 during these runs, so
ranges are given; T1652 measured 46 ms for a 92 KB component on the same machine.

| | Measured | |
|---|---|---|
| Cold compile (`Component::new`), 4 runs of 3 | medians **6.8 s, 9.5 s, 9.8 s, 8.9 s** (range 5.9–10.6 s) | about 1 MB of wasm a second under this load. Workspace wasmtime has no `parallel-compilation` feature, so it compiles on one thread (G7) |
| First load through the cache (compile, then write the entry) | 5.6–10.0 s | what a user waits after installing or updating it |
| Cached load (deserialize the entry), 4 runs of 5 | medians **144, 241, 281, 234 ms** (min 131 ms) | every launch after the first |
| Instantiate and `init` | 0.7–4.8 ms | |
| Resident memory | compiled component **+83–85 MiB**; one instance **+2.3–2.7 MiB**; after the calls below, +11 MiB more | `ps -o rss` |

## Latency and memory

Each call timed in the host around the export call (`run-command` for a format,
`handle-events` with a `buffer-opened` for a check), so it includes `buffer.read` of the
text and the reply's import; the plugin's own timing of the ruff work alone, from its debug
log, in brackets. Files generated from a 30-line block of ordinary unformatted Python
(classes, a bare `except`, `%` formatting, unused names), so a 10,017-line file has 1,619
findings. Median of 9 calls (5 for 10,000), with the minimum.

| File | Format | Check | Linear memory after |
|---|---|---|---|
| 128 lines | **0.61 ms** (min 0.59) [0.59 ms] | **0.61 ms** (min 0.58) [0.56 ms] | 3,392 KiB |
| 1,027 lines | **2.0 ms** (min 2.0) [2.0 ms] | **2.2 ms** (min 1.9) [1.9 ms] | 4,416 KiB |
| 10,017 lines | **38 ms** (min 23) [36 ms] | **33 ms** (min 23) [23 ms] | 15,040 KiB |

- **Call deadline** (`CALL_DEADLINE`, 100 ms of the plugin's own time): a 10,000-line file
  leaves 2.6–4× headroom under this load. Linear, as these are, a file of about 30,000 lines
  would reach it, and a call past it unloads the plugin (G9).
- **Memory** (`MEMORY_BYTES`, 64 MiB): 15 MiB at 10,000 lines, and wasm memory never shrinks,
  so the instance keeps what its largest file needed.
- **Native ruff** for scale: `ruff format` and `ruff check` of the same 10,017-line file
  through stdin take 20–30 ms and 50–80 ms of wall time, process start included. The plugin
  is about as fast; the wasm cost is in loading it, not running it.
- In the harness the host's `formatting.answer` and `diagnostics.publish` were unattached
  and failed at once, so the reply's checks and the edit's application aren't counted;
  the T1356 and diagnostics hosts are what count them.

## Output parity

`extensions/plugins/ruff/tests/parity.rs` runs `ruff_core` (the plugin's code, natively) and
native `ruff` 0.17.7 on two sample projects in `tests/fixtures`, each copied to a temporary
folder first so no settings file above it applies:

- `default`: no settings file. A package (`app/`) with unformatted code, a file with syntax
  errors, and a script with `noqa` comments. Native ruff finds 15 problems of 10 codes
  (`B006`, `E722`, `EXE001`, `F401`, `F841`, `I001`, `S110`, `UP006`, `UP035`,
  `invalid-syntax`: ruff 0.17's default rule set is wider than `E4`, `E7`, `E9`, `F`).
- `configured`: a `pyproject.toml` with `line-length`, a `select` of nine rule families, an
  `ignore`, `per-file-ignores` for `tests/*`, and `[tool.ruff.format]` single quotes, tabs
  and docstring code formatting; and `legacy/ruff.toml`, which `extend`s it and overrides the
  line length, rules and quote style. 22 problems of 13 codes. It sets `force-exclude` and
  excludes `src/shop/generated.py`, which both sides leave alone: `ruff format` gives its text
  back, `ruff check .` skips it, and the plugin skips it too (`ruff_core::excluded`, ruff's
  `match_any_exclusion`), as it would a buffer of that file.

For every `.py` file the format output (or a syntax error on both sides) equals `ruff format
--stdin-filename <file>`, and the set of findings equals `ruff check --output-format json`'s
over the project: file, code, message, start and end line and column, and each fix's edits.
Both tests pass. They skip, with a note, when `ruff` on `PATH` isn't 0.17.7, which is so in
the gate, so they run by hand:

```zsh
uv tool install ruff==0.17.7      # or a venv's bin first on PATH
cargo test --manifest-path extensions/plugins/ruff/Cargo.toml
```

The comparison is of the plugin's code compiled natively. The component runs the same code;
the harness above checked it formats and checks without error, not byte for byte. A
follow-up's workbench test (as `first_party_todos.rs` loads todos) can compare the
component's answers too.

After review rounds 1 and 2 the plugin hands bulk checks to a background job, follows a
buffer's language, tracks the settings' `extend` chain and honours `force-exclude` (G1, G3);
the component grew by 19,297 bytes to 9,204,075. The measurements above are of the round-0
build, and the job path is tested natively, not yet in the host.

## Findings: what the plugin API lacked

Numbered for the design card to turn into cards.

- **G1. No timer.** A plugin can't schedule anything, so a check can't be debounced to "after
  the typing stops". The plugin checks each buffer once per delivery of events, and the
  host merging a buffer's changes while a check runs is all the debounce there is: on a
  10,000-line file that is a 23–33 ms check after nearly every keystroke, on the plugin's
  thread. Wants either a timer import (`after(ms) -> ticket`, delivered as an event) or a
  per-subscription quiet period for `buffer-changed`. The same lack shapes bulk work: a
  settings save or a lag makes every Python buffer due, and checking them all in one call
  could pass the host's 100 ms deadline and unload the plugin. With no timer to ask for a
  later call, the plugin checks until 20 ms are spent, the focused buffer first, and hands the
  rest to a background job (`jobs`), whose worker store reads, checks and publishes each
  buffer; `job-finished` is the host's call back, and hands off what came due meanwhile
  (`src/schedule.rs`, tested in `tests/schedule.rs` as the host calls it: events or a job's
  end, nothing else). It costs the `jobs` capability, a "Checking Python with Ruff" entry in
  Runs for work that isn't the user's, and a second instance's memory; a timer, or a
  `buffer-changed` quiet period, would do without.
- **G2. Settings outside the open folders.** `fs.read:workspace` preopens only the open
  folders, so a `pyproject.toml` in a folder above the one opened (ruff walks every ancestor)
  and the user's `~/.config/ruff` are invisible: the plugin silently uses ruff's defaults
  where native ruff wouldn't. Wants a read-only grant of named settings files up the
  ancestors (`fs.read:config` for `pyproject.toml`, `ruff.toml`, `.ruff.toml` and the user's
  config directory), or the host resolving them.
- **G3. No notice of settings changes made outside the editor.** The plugin drops its
  cached settings when a settings file, or a file their `extend` chain read, is saved in the
  editor (`buffer-saved`), and on `lagged`, since a dropped event may have been such a save. A `git
  checkout` or another editor changing `pyproject.toml` goes unseen until reload. Wants
  file-change events for named files under the roots.
- **G4. Fixes need a language provider, and diagnostics carry no data.** Ruff's fixes (safe
  ones for 327 of the 1,619 findings above, unsafe ones for 323 more) could be offered through `language`'s code actions, which
  needs the `language` capability, a provider for `python` with `code-actions`, and a check
  run again inside the host's 100 ms answer wait, since a published diagnostic carries no
  fix or `data` to link the action to. A `data` field on `diagnostic`, handed back in
  `code-actions`, would save the recheck. Also missing: diagnostic tags (`unnecessary`,
  `deprecated`; ruff tags unused imports and variables) and a "fix all" or "organize imports"
  path besides commands.
- **G5. The plugin's formatter comes last.** A Python language server that formats, or a
  `[formatters.python]` command, wins over it (`docs/plugins/authoring.md`, Formatting). For
  toolchain-free formatters to be the default, the user needs to choose a plugin's formatter
  for a language, and the first-open toast in the plan to offer it.
- **G6. No range formatting.** The formatting API formats a whole document. Ruff has
  `format_range`; Format Selection would need a `range` in the request.
- **G7. Load cost, and no activation by language.** 6–10 s to compile once, 0.13–0.35 s and
  85 MB resident on every launch, for a plugin that does nothing until a Python file opens.
  Levers, cheapest first: load a plugin on the first buffer of a language its manifest
  names (manifest activation events, which the plugin manifest lacks); compile at install
  time, in the background, so the first use doesn't wait; turn on wasmtime's
  `parallel-compilation` (T1652 found it off). The cache entry is 20 MB per wasmtime
  version.
- **G8. A deep expression unloads the plugin.** An expression nested 1,000 parentheses deep
  (700 is fine) traps with `StackOverflow`, wasmtime's call-stack limit (`max_wasm_stack`),
  and the host unloads the plugin, so a pathological or generated file turns format and
  check off until a reload; native ruff handles 3,000. Wants a per-plugin stack size in the
  manifest or limits, or a trap that fails the one call without unloading. A plugin-side
  guard (refuse a file whose bracket depth passes a bound before parsing) is possible today.
- **G9. A panic or an overrun unloads the plugin.** With `panic = "abort"`, any panic in ruff
  traps; so does a call past the deadline, as a 30,000-line file's would be. Same want as
  G8. For big files the check could move to a background job (`jobs`: a worker store's
  editor imports work under the plugin's grants, so it can read the buffer), at the cost of
  a worker instance and a job per check; a design card should weigh that against a bigger
  deadline for this tier.
- **G10. Licences.** Run against this repo's `deny.toml`, the plugin's graph fails four
  licences: `colored` and `version-ranges` (MPL-2.0), `libcst` (MIT AND PSF-2.0) and
  `ruff_unicode_names2` (… AND Unicode-DFS-2016). Ruff itself is MIT. Shipping it in the
  signed index needs the user to widen the allowlist (`regatta.toml`'s rule) and a
  third-party notice file in the archive, which `build-plugin-registry.sh` includes only if
  it is named `LICENSE*` or `README*`.
- **G11. The 16 MiB read limit.** The host refuses a component over `MAX_READ_BYTES`
  (`HostedPlugin::load`), and this one is 55% of it. Biome, with formatters and linters for
  half a dozen languages, may not fit. The component limit wants to be its own, nearer
  `MAX_ARCHIVE_BYTES`.
- **G12. Notebooks and paths.** `.ipynb` buffers are skipped (the editor shows them as JSON,
  and the API can't hand over cells). On Windows a buffer's guest path is `/C:/…`; whether
  ruff's path handling (per-file ignores, package roots) works on it under WASI is untested.

What it didn't lack: the buffer's path comes with its snapshot and its `buffer-opened`, the
host replays `buffer-opened` for buffers already open when the plugin loads, and the
formatting and diagnostics APIs fit ruff as they are.

## Biome

From reading biome's workspace (`github.com/biomejs/biome`, `crates/`), not a build:

- **Formatters: yes, the same way.** `biome_formatter`, `biome_js_formatter`,
  `biome_json_formatter`, `biome_css_formatter`, their parsers and `biome_fs` are on
  crates.io at 0.7.3 (2026-11-18). They are plain Rust over `biome_rowan` trees, as ruff's
  formatter is.
- **Linter and configuration: not from crates.io.** `biome_js_analyze` on crates.io is 0.5.7
  from 2024, and `biome_service` (the workspace that reads `biome.json`, resolves settings
  per file and runs the analyzers) and `biome_configuration` aren't published at all. A biome
  plugin would take them as a git dependency on a pinned biome commit, building its own lock.
- **Wasm is already a target upstream**: `biome_wasm` builds `biome_service` for
  `wasm32-unknown-unknown` over a `MemoryFileSystem`, the same pattern a plugin wants (buffer
  text in, settings files read through WASI). What may need care on wasip2:
  `biome_service` depends on `notify` (a file watcher with no WASI backend), `rayon` (which
  must run on the calling thread, as wasip2 has no threads) and `getrandom` with the `js`
  feature; `biome_wasm` compiles, so these are cfg'd or harmless on wasm32, but that is
  unverified for wasip2.
- **Size:** likely bigger than ruff's, since one component carries JS, TS, JSON, CSS,
  GraphQL and HTML; G11 applies first.

## Appendix A. The measurement harness (not committed)

`crates/fe-plugin/tests/zz_measure_ruff.rs`, run with `tempfile`, `dunce` and
`wasmtime-wasi` (all workspace dependencies) added to fe-plugin's `[dev-dependencies]`, after
`extensions/plugins/ruff/build.zsh`:

```zsh
cargo test --release -p fe-plugin --test zz_measure_ruff -- --nocapture
```

Its store is the host's in what matters: the same engine settings (component model, epoch
interruption, with no ticker so nothing interrupts), `kiln_plugin::runner::wasi_context` for
the plugin's grants over one project folder, `StoreLimiter` with the default limits, and the
kiln and fastedit imports; calls are synchronous rather than the host's async ones. No
`define_unknown_imports_as_traps`: with it, wasmtime defines the component's
`wasi:random/insecure-seed@0.2.9` as a trap over the linker's semver-compatible 0.2.6, and the
first `HashMap` traps.

```rust
// TEMPORARY measurement harness for T2471 (ruff as a wasm plugin). Not committed.
// Needs `wasmtime-wasi.workspace = true` and `tempfile.workspace = true` in fe-plugin's
// [dev-dependencies] for the run. Run with --release.
#![allow(clippy::all)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fe_buffer::Buffer;
use fe_plugin::editor::{BufferAccess, BufferText, Proposal, State};
use fe_plugin::{EditorExtension, HostState};
use kiln_command::capability::{Capability, Grants};
use kiln_plugin::bindings::Error;
use kiln_plugin::bindings::kiln::extension::events::{BufferOpened, Event};
use kiln_plugin::cache::ComponentCache;
use kiln_plugin::engine::PluginEngine;
use kiln_plugin::fs::Workspace;
use kiln_plugin::limits::{Limits, StoreLimiter};
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

const WASM: &str = "../../extensions/plugins/ruff/ruff.wasm";

struct Data {
    host: HostState,
    wasi: WasiCtx,
    table: ResourceTable,
    limiter: StoreLimiter,
}

impl WasiView for Data {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

#[derive(Default)]
struct Buffers(HashMap<u64, (Buffer, String)>);

impl BufferAccess for Buffers {
    fn snapshot(&mut self, buffer: u64) -> Option<BufferText> {
        let (text, path) = self.0.get(&buffer)?;
        Some(BufferText {
            snapshot: text.snapshot(),
            version: 1,
            path: Some(path.clone()),
            language: Some("python".into()),
        })
    }
    fn edit(
        &mut self,
        _: u64,
        _: u64,
        _: Vec<(std::ops::Range<usize>, String)>,
        _: fe_buffer::Origin,
    ) -> Result<u64, Error> {
        unreachable!()
    }
    fn propose(&mut self, _: u64, _: Proposal) -> Result<(), Error> {
        unreachable!()
    }
}

fn rss_kib() -> u64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().parse().unwrap()
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

/// About `lines` lines of ordinary, unformatted Python with lint findings.
fn python(lines: usize) -> String {
    let mut text = String::from("import os, sys\nimport json\n\n\n");
    let mut i = 0;
    while text.lines().count() < lines {
        text.push_str(&format!(
            r#"class Order{i}(object):
    """An order, number {i}."""
    def __init__(self, items = None, discount = 0.0):
        self.items = items or []
        self.discount=discount
    def add(self, name, price, quantity = 1):
        if name == None: raise ValueError('name')
        self.items.append({{'name':name,'price':price,'quantity':quantity}})
        return self
    def total(self):
        total = 0
        for item in self.items:
            total += item['price']*item['quantity']
        return total * (1-self.discount)
    def describe(self):
        return "Order %d with %d items costing %.2f" % ({i}, len(self.items), self.total())


def process_{i}(orders, verbose = False):
    result = []
    for o in orders:
        try:
            t = o.total()
        except:
            continue
        if verbose: print("order", o, t)
        result.append( t )
    unused_{i} = len(result)
    return sorted(result, key = lambda x : -x)


"#
        ));
        i += 1;
    }
    text
}

#[test]
fn zz_measure_ruff() {
    let bytes = std::fs::read(WASM).unwrap();
    println!("MEASURE component {} B", bytes.len());

    // Load, as the host does it: its engine, through its compile cache.
    let shared = PluginEngine::shared().unwrap();
    let mut cold = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        Component::new(shared.engine(), &bytes).unwrap();
        cold.push(t.elapsed());
    }
    println!("MEASURE cold compile: median {:?} of {cold:?}", median(cold.clone()));
    let dir = tempfile::tempdir().unwrap();
    let cache = ComponentCache::new(dir.path().join("plugins"));
    let t = Instant::now();
    cache.load(shared.engine(), &bytes).unwrap();
    println!("MEASURE first cached load (compile + write): {:?}", t.elapsed());
    let mut cached = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        cache.load(shared.engine(), &bytes).unwrap();
        cached.push(t.elapsed());
    }
    assert_eq!(cache.compiled(), 1);
    let entry = std::fs::metadata(cache.entry_path(shared.engine(), &bytes)).unwrap().len();
    println!("MEASURE cached load: median {:?} of {cached:?}; entry {entry} B", median(cached.clone()));

    // A store as the host's: epoch interruption on (no ticker, so no interrupts), its WASI
    // context and limits, its imports. Calls are synchronous here.
    let mut config = Config::new();
    config.wasm_component_model(true).epoch_interruption(true);
    let engine = Engine::new(&config).unwrap();
    let rss0 = rss_kib();
    let component = Component::new(&engine, &bytes).unwrap();
    let rss_compiled = rss_kib();
    let mut linker = Linker::<Data>::new(&engine);
    wasmtime_wasi::p2::add_to_linker_sync(&mut linker).unwrap();
    kiln_plugin::bindings::add_to_linker(&mut linker, |data: &mut Data| &mut data.host.kiln).unwrap();
    use fe_plugin::fastedit::editor::{buffer, diagnostics, formatting};
    buffer::add_to_linker::<_, HasSelf<HostState>>(&mut linker, |data: &mut Data| &mut data.host).unwrap();
    diagnostics::add_to_linker::<_, HasSelf<HostState>>(&mut linker, |data: &mut Data| &mut data.host).unwrap();
    formatting::add_to_linker::<_, HasSelf<HostState>>(&mut linker, |data: &mut Data| &mut data.host).unwrap();
    let imports: Vec<String> = component
        .component_type()
        .imports(&engine)
        .map(|(name, _)| name.to_owned())
        .collect();
    println!("MEASURE imports: {imports:?}");
    // Fails here if it imports what the host doesn't link (the fastedit interfaces it doesn't
    // use are left out of this linker; none of the rest should be).
    if let Err(error) = linker.instantiate_pre(&component) {
        println!("MEASURE unlinked before traps: {error:#}");
    }
    // No define_unknown_imports_as_traps: it shadows the semver-matched WASI 0.2.6 definitions.

    let project = tempfile::tempdir().unwrap();
    let project = dunce::canonicalize(project.path()).unwrap();
    let grants: Grants = ["commands", "buffer.read", "buffer.write", "decorations", "fs.read:workspace"]
        .iter()
        .map(|c| Capability::parse(c).unwrap())
        .collect();
    let mut buffers = Buffers::default();
    for lines in [100, 1_000, 10_000] {
        let path = project.join(format!("gen_{lines}.py"));
        let text = python(lines);
        std::fs::write(&path, &text).unwrap();
        buffers.0.insert(lines as u64, (Buffer::new(&text), path.to_str().unwrap().to_owned()));
    }
    let buffers = Arc::new(Mutex::new(buffers));
    let logged = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&logged);
    let limits = Limits::default();
    let data = Data {
        host: HostState {
            kiln: kiln_plugin::bindings::HostState::new(Box::new(move |_, message| {
                sink.lock().unwrap().push(message);
            })),
            editor: State::new("tenmoku.ruff", &grants, &limits, Box::new(Arc::clone(&buffers))),
            ..HostState::default()
        },
        wasi: kiln_plugin::runner::wasi_context(&grants, &Workspace { roots: vec![project.clone()] }),
        table: ResourceTable::new(),
        limiter: StoreLimiter::new(&limits),
    };
    let mut store = Store::new(&engine, data);
    store.limiter(|data| &mut data.limiter);
    store.set_epoch_deadline(u64::MAX / 2);
    let t = Instant::now();
    let pre = linker.instantiate_pre(&component).unwrap();
    let extension = fe_plugin::EditorExtensionPre::new(pre).unwrap().instantiate(&mut store).unwrap();
    let init = extension.call_init(&mut store).unwrap();
    println!("MEASURE instantiate + init: {:?} ({init:?})", t.elapsed());
    let rss_instance = rss_kib();
    println!(
        "MEASURE rss: before {rss0} KiB, compiled +{} KiB, instantiated +{} KiB",
        rss_compiled - rss0,
        rss_instance - rss_compiled
    );

    let take_log = |logged: &Arc<Mutex<Vec<String>>>| std::mem::take(&mut *logged.lock().unwrap());
    take_log(&logged);
    for lines in [100u64, 1_000, 10_000] {
        let n = if lines >= 10_000 { 5 } else { 9 };
        let mut formats = Vec::new();
        for _ in 0..n {
            let args = format!("{{\"request\": 1, \"buffer\": {lines}, \"version\": 1, \"language\": \"python\"}}");
            let t = Instant::now();
            let reply = extension
                .kiln_extension_command_handler()
                .call_run_command(&mut store, &"tenmoku.ruff.format".to_owned(), &args);
            formats.push(t.elapsed());
            if formats.len() == 1 {
                println!("MEASURE format {lines} reply: {reply:?}");
            }
        }
        let format_log = take_log(&logged);
        let mut checks = Vec::new();
        for _ in 0..n {
            let events = vec![Event::BufferOpened(BufferOpened {
                buffer: lines,
                version: 1,
                path: Some(buffers.lock().unwrap().0[&lines].1.clone()),
                language: Some("python".into()),
            })];
            let t = Instant::now();
            extension
                .kiln_extension_event_handler()
                .call_handle_events(&mut store, &events)
                .unwrap();
            checks.push(t.elapsed());
        }
        let check_log = take_log(&logged);
        println!(
            "MEASURE {lines} lines: format median {:?} (min {:?}), check median {:?} (min {:?})",
            median(formats.clone()),
            formats.iter().min().unwrap(),
            median(checks.clone()),
            checks.iter().min().unwrap()
        );
        println!("MEASURE   format log: {:?}", format_log.iter().filter(|l| l.starts_with("formatted")).last());
        println!("MEASURE   check log: {:?}", check_log.iter().filter(|l| l.starts_with("checked")).last());
        println!("MEASURE   other log: {:?}", check_log.iter().chain(&format_log).filter(|l| !l.starts_with("checked") && !l.starts_with("formatted")).collect::<Vec<_>>());
    }
    println!("MEASURE rss after calls: +{} KiB over instantiated", rss_kib() - rss_instance);

    // Deep nesting, with no `stacker`: the last, since a trap poisons the store.
    for depth in [100usize, 300, 500, 700, 1_000] {
        let text = format!("x = {}1{}\n", "(".repeat(depth), ")".repeat(depth));
        let path = project.join(format!("deep_{depth}.py"));
        buffers.lock().unwrap().0.insert(depth as u64 + 1_000_000, (Buffer::new(&text), path.to_str().unwrap().to_owned()));
        let events = vec![Event::BufferOpened(BufferOpened {
            buffer: depth as u64 + 1_000_000,
            version: 1,
            path: Some(path.to_str().unwrap().to_owned()),
            language: Some("python".into()),
        })];
        let checked = extension.kiln_extension_event_handler().call_handle_events(&mut store, &events);
        let args = format!("{{\"request\": 1, \"buffer\": {}, \"version\": 1, \"language\": \"python\"}}", depth + 1_000_000);
        let formatted = match &checked {
            Ok(()) => format!("{:?}", extension.kiln_extension_command_handler().call_run_command(&mut store, &"tenmoku.ruff.format".to_owned(), &args)),
            Err(_) => "not tried".into(),
        };
        println!("MEASURE nesting {depth}: check {:?}, format {formatted}", checked.as_ref().map_err(|e| format!("{:?}", e.downcast_ref::<wasmtime::Trap>())));
        if checked.is_err() || formatted.starts_with("Err") {
            break;
        }
    }
}
```
