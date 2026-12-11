---
task_uid: "01m9f4dnv836evgcw1q8a2bzc0"
task: "T893"
rev: 3
type: "docs"
complexity: "m"
criteria:
  - id: "C1"
    text: "docs/decisions/\u003clane\u003e-ecosystem-setup.md exists with sections Status, Today, Environment, Project-local tools, Tools index schema, Node and other runtimes, Tools directory layout, Update and uninstall, Trust and consent, Install UI, Wasm packs, Ecosystem packs and first open, Startup budget, Card breakdown, Out of scope and open questions; each ends in a decision or a named open question"
    required: true
    manual: false
  - id: "C2"
    text: "Status quotes the user's request and approval of 2026-12-10, including 'we can't wait on starting login shell for anything', names the user as approver, says no code changed, and records the reversal of lsp-client.md Q2 and of the debugger record's D14 pins-in-the-app and 'js-debug not installed by Tenmoku'; docs/decisions/lsp-client.md has a one-line pointer to it under Q2"
    required: true
    manual: false
  - id: "C3"
    text: "Tools index schema gives one schema for wasm packs and native tools with per OS/arch URL, SHA-256, size and entry count, keeps PluginEntry's unknown-key tolerance, and has worked example entries for typescript-language-server and ruff"
    required: true
    manual: false
  - id: "C4"
    text: "Startup budget states, for each part, what runs when and on which thread; nothing on the startup path or the main thread waits for the login shell, a project environment, a download or an install"
    required: true
    manual: false
  - id: "C5"
    text: "Card breakdown lists cards of size s or m only, each with scope files from a named landed precedent commit, dependencies, Linux-OK or Mac-only and new test files, and says for T1860, T1867 and T2314 whether each is superseded, rescoped or kept"
    required: true
    manual: false
  - id: "C6"
    text: "No implementation card is filed by this card, and no file but the decision doc and the Q2 pointer changes"
    required: true
    manual: false
  - id: "C7"
    text: "Trust and consent and Out of scope and open questions record re-opening the write gate as named open questions owned by Mac T2469 and Mac T2470: existing write grants after the gate reopens (including formatter configuration and TypeScript plugins that run project code), a granted plugin adding a sourced direnv or mise script, and resolutions in flight when a grant arrives or the gate closes; each gives the doc's preferred fail-closed answer"
    required: true
    manual: false
  - id: "C8"
    text: "Trust and consent and Out of scope and open questions record the tools-directory overlap edges as named open questions Q11-Q13 owned by Mac T2470 (and Mac T2469 only where environment capture is involved): an install forged during an overlap that a crash leaves behind, installs in flight when a grant arrives, and a plugin replacing the tools lock file; each gives the doc's preferred fail-closed answer"
    required: true
    manual: false
---

# Design out-of-the-box setup for popular ecosystems: the whole login environment in the background, project-local tools in trusted roots, wasm formatter and linter packs (ruff, biome), signed native downloads for heavy servers and debuggers, and a Set up offer on first open (Mac T2468)

# Design: out-of-the-box setup for popular ecosystems

## Why

USER (2026-12-10): "What can we do to provide a seamless out of the box dev experience for popular
ecosystems?" The lead proposed five parts (below) and the user approved them: "Go with the approach.
However, we can't wait on starting login shell for anything. It should be asynchronous in the
background. Fast startup is one of our signature features."

So the hard rule for every part: **nothing on the startup path, and nothing on the main thread, waits
for the login shell, a project environment, a download or an install.** They run in the background and
what needs them (language servers, debug adapters, runs and tasks, formatters) starts, or restarts, when
they arrive.

This card writes the decision record and the card breakdown. It changes no code.

## The five parts

1. **Environment.** The user's whole login environment, not only `PATH` (today `LoginPath`,
   `crates/fe-lsp/src/launcher.rs` ~621-700, runs `<shell> -l -c 'printf "%s\n" "$PATH"'` with a 2 s
   timeout: PATH only, no `.zshrc`, so nvm/mise/pyenv activated there, and `JAVA_HOME`, `GOPATH`,
   `DOTNET_ROOT`, are missed). Plus per-project resolution through mise or direnv when the root has
   `.mise.toml`, `mise.toml`, `.tool-versions` or `.envrc`. The background whole-environment capture is
   already carded (the two env cards filed with this one); this record designs the per-project layer
   on top of it and records how the two compose.
2. **Project-local tools in trusted roots:** `node_modules/.bin` (deliberately skipped today:
   `LoginPath::resolve` and `find_executable` docs, launcher.rs ~741/796), `vendor/bin`,
   `bundle exec`; gated by the existing trust and consent (`crates/fe-workbench/src/trust.rs`,
   `lsp_project_consent.rs`, and T2314's record-at-trust rule for in-root environments).
3. **Wasm packs:** formatters, linters and toolchain-free servers as wasm32-wasip2 plugins through the
   existing plugin host (kiln-plugin; `crates/fe-plugin/src/formatting.rs` and `diagnostics.rs`;
   `crates/fe-workbench/src/plugin_format.rs`; `extensions/plugins/*` as precedent), published in the
   signed index (`crates/fe-registry/src/plugins.rs`, `crates/fastedit/src/plugin_registry_install.rs`).
   First: ruff (Python format + lint) and biome (JS/TS/JSON/CSS format + lint).
4. **Native downloads for heavy servers and debuggers:** a pinned URL + SHA-256 + size per OS/arch in
   the signed index, installed into a managed tools directory in the data directory, an **Install**
   button replacing today's text hints (`ServerSpec.install`; `crates/fe-lsp/l10n/en-US/fe-lsp.ftl`
   `lsp-server-not-found-install`; `LspManager::missing_add_on`, `crates/fe-lsp/src/manager.rs`
   ~1562; `crates/fe-dap/l10n/en-US/debug.ftl` `dap-hint-*` ~51-55), trusted roots only. JS/TS first:
   typescript-language-server, eslint, prettier (or biome through its pack) and js-debug.
5. **Ecosystem packs and first open:** detect the project kind on open (`Cargo.toml`, `package.json`,
   `pyproject.toml`, `go.mod`, …) and offer one **Set up** toast reusing the grammar prompt
   (`crates/fe-workbench/src/grammar_prompt.rs`); format on save on by default when the project has
   formatter config.

## Decisions this reverses

- `docs/decisions/lsp-client.md` **Q2** (~line 1850), decided (a) "never install or bundle servers"
  on 2026-10-06: reversed to (b) "download on demand into the data directory, pinned versions and
  checksums", by the user's approval above. Record the reversal in this doc and add a one-line
  pointer under Q2 in lsp-client.md (both files are in scope).
- `docs/decisions/r1b9dw3g0g-debugger.md` §3 "Installing" (~536-561) and D14: pins compiled into the
  app (`extensions/debug-adapters/pack.toml`), and "not installed by Tenmoku: lldb-dap, delve,
  js-debug". D14 is generalised: one installer for servers, adapters and tools, pins in the signed
  index, and js-debug is installable. Say what happens to T1860 (D14, inbox, size l) and T1867 (D23b
  js-debug, inbox): superseded, rescoped or kept, and why.

## Inputs to read

- `crates/fe-lsp/src/launcher.rs` (LoginPath, `resolve_local`, `python_env`), `crates/fe-lsp/src/python_env.rs`
  and `docs/decisions/ezve8a441s-python-env.md`.
- `crates/fe-host/src/process.rs` (`ProcessHost::login_path`, `LoginShell`, `ProcSpec::on_login_path`)
  and `crates/fe-workbench/src/run_process.rs` (`SystemLoginShell`).
- `crates/fe-dap/src/registry.rs`, `crates/fe-dap/src/launcher.rs`, `crates/fe-workbench/src/debug_session/launch.rs`.
- `crates/fe-registry/src/grammars.rs` (`Index`), `plugins.rs` (`PluginEntry`, `MAX_ARCHIVE_BYTES`
  64 MiB, unknown-key rule), `crates/fastedit/src/plugin_registry_install.rs`,
  `crates/fastedit/src/grammar_install.rs`, `docs/release/plugin-registry.md`.
- `docs/decisions/c1pt00h80c-grammar-fetch.md`, `pp118n3cn5-grammar-prompt.md`,
  `mmjrn0hj4f-grammar-prompt-packs.md`, `dqsjfernkt-plugins-stage-3.md`,
  `vmtnmkay62-extensions-and-plugins.md`.
- Trust and consent: `crates/fe-workbench/src/trust.rs`, `lsp_consent.rs`, `lsp_project_consent.rs`
  (+ `lsp_project_consent/`), `debug_consent.rs`, `run_consent.rs`; T2314 (blocked, lent to argon).
- Project markers: `crates/fe-project/src/folder_markers.rs`, root markers in `crates/fe-lsp/src/registry.rs`,
  task detection in fe-workbench.
- T2120's audit (`docs/decisions/xv8h6aqmft-first-five-minutes.md`) if it has landed: its gap list is
  evidence for which ecosystem gaps matter most. Don't wait for it.

## Deliverable

`docs/decisions/<lane>-ecosystem-setup.md` with these sections, each ending in a decision or a named
open question:

1. **Status**: proposed; quotes the user's request and approval (2026-12-10) and the startup rule;
   names the user as approver; says no code changed.
2. **Today**: what a fresh install does for Rust, Python, JS/TS and Go projects, with file:line for
   each finding: how commands are found, the hints shown when not, where the login shell runs and
   what waits for it.
3. **Environment**: how the background whole-environment capture (the env cards) composes with a
   per-project layer: mise (`mise env --json`) and direnv (`direnv export json`) run in trusted roots
   only, in the background, never `direnv allow` on the user's behalf; caching and invalidation (the
   watcher on `.envrc`, `.mise.toml`, `.tool-versions`); which consumers get the root's environment
   (servers, adapters, runs, formatters, terminals?) and the restart rule when it changes; remote
   windows.
4. **Project-local tools**: lookup order (project-local, managed tools dir, login PATH), which servers
   and tools look in `node_modules/.bin`, `vendor/bin`, or run under `bundle exec`, and how trust and
   consent cover a program under the root (consistent with T2314: record at trust, ask when it changes).
5. **Tools index schema**: one schema in the signed index for wasm packs and native tools. Per tool:
   id, version, licence, kind (wasm plugin or native archive), what it provides (server spec name,
   adapter, formatter or linter languages), per OS/arch target its URL, SHA-256, size and entry count,
   which paths to keep and the program to run, and whether it's fetched from upstream or built by us.
   Unknown-key tolerance as `PluginEntry` has it, so older apps keep the whole index. Size caps for
   native archives. A worked example entry for typescript-language-server and for ruff.
6. **Node and other runtimes**: typescript-language-server, eslint, prettier and js-debug need Node.
   Decide: the user's Node (found through the environment), a managed Node download, or both.
7. **Tools directory layout**: under the data dir, per tool and version; staging and rename into place;
   a lock for concurrent windows and processes; multi-user permissions (the T1909 umask lesson);
   macOS quarantine on checked files only (debugger record §10); Windows.
8. **Update and uninstall**: how a newer index version is offered or applied, when an old version is
   removed (not while a process uses it), an uninstall path, and where installed tools are listed.
9. **Trust and consent**: nothing downloads without a click; installs offered only for trusted roots;
   how a managed tool relates to `lsp_consent` and `lsp_project_consent` (it is Tenmoku's, not the
   project's); remote windows.
10. **Install UI**: the Install button replacing each text hint (LSP status, add-on missing, debug
    adapter hints), progress, failure and retry, accessibility, strings through the catalogue; reuse
    of the grammar prompt and notification inbox rather than new widgets (AGENTS.md).
11. **Wasm packs, ruff and biome**: upstream ships only wasm-bindgen builds for wasm32-unknown-unknown
    (ruff: `ruff_wasm` on crates.io 0.17.x and npm `@astral-sh/ruff-wasm-*`; biome: `biome_wasm`,
    `publish = false`, npm `@biomejs/wasm-*`), so a wasip2 component is ours to build from upstream
    crates: which crates and versions, crates.io or git pins, config discovery (`pyproject.toml`,
    `ruff.toml`, `biome.json`) through which plugin capability, size against the 64 MiB cap, load and
    format latency (cite the ruff spike card's numbers if it has landed), formatter precedence against
    language-server and external formatters, lint results through the diagnostics API, licences
    (MIT; MIT OR Apache-2.0) and NOTICE.
12. **Ecosystem packs and first open**: the pack format (an ecosystem's markers and its tools), a table
    for Rust, Python, JS/TS, Go, Java and C#; detection off the main thread; the single Set up toast
    with Not now and Don't ask, reusing `grammar_prompt.rs`; the format-on-save default from formatter
    config (which files count), as a per-project default that never overrides an explicit setting.
13. **Startup budget**: for each part, what runs when, on which thread, and how its cost is checked
    (`tenmoku --perf`).
14. **Card breakdown**: phases; cards of size s or m only (never l), each landable alone with title,
    scope files taken from the closest landed precedent's `git show --stat` (name files, not wide
    globs), dependencies, Linux-OK or Mac-only and new test files; which existing cards each one
    supersedes or extends (T1860, T1867, T2314, the env cards). It includes the **restart card**: the
    env-capture card starts servers, runs and adapters at once from the last session's saved capture,
    so when the fresh capture lands and differs (a changed `.zshrc`, a new nvm default), what started
    with the old environment and is affected (its command resolves elsewhere, or a variable it got
    changed) restarts once, quietly, without losing open documents; say which kinds restart and which
    only use the new environment next time.
15. **Out of scope and open questions**.

## Notes

No implementation card is filed by this card; when it lands the lead brings the doc to the user. Touch
no file but the doc and the one-line Q2 pointer in `docs/decisions/lsp-client.md`.

## Lead decision (12-10, from the Mac lead)

Review rounds raised F1, F7 and F9, all about re-opening the plugin write gate: write grants that stay active after the user reopens it (and formatter configuration and TypeScript plugins that run project code), a granted plugin adding a script that direnv or mise sources, and resolutions already in flight when a grant arrives or the gate closes. A design doc can't settle every state-machine edge; the implementation cards will, with tests. So the doc does not try to close them. It records each as a named open question under Trust and consent (and in Out of scope and open questions), owned by Mac T2469 (environment capture) and Mac T2470 (environment for runs and DAP), and gives the doc's preferred answer for each in one or two sentences: the fail-closed direction the implementation card should take. A reviewer should hold the doc to recording them clearly with an owner and a preferred answer, not to resolving them.

## Lead decision, round 3 (12-10, from the Mac lead)

Review round 3 raised F10, F17 and F18, all on §7.3's tools-directory overlap rule (ES-36). These are the same kind of state-machine edges as F1, F7 and F9, so they get the same treatment. The doc records each as a named open question under Trust and consent (and in Out of scope and open questions), owned by Mac T2470 (the tools-directory overlap and its lock) and by Mac T2469 only where environment capture is involved. Each gives the doc's preferred fail-closed answer in one or two sentences:

- **Q11 (F10).** The problem: a crash during an overlap, followed by a restart without that root open, leaves a forged install. Preferred answer: per-file SHA-256 in the signed tools.json, checked before the first launch of each version in every app session. Nothing on disk is trusted.
- **Q12 (F17).** The problem: installs already downloading or unpacking when a grant arrives. Preferred answer: the grant path cancels and joins the in-flight installs and discards their staging before the preopen turns writable. A commit re-checks the overlap under the lock.
- **Q13 (F18).** The problem: a plugin can replace the tools `.lock` file. Preferred answer: coordinate through a lock outside every workspace (a Linux abstract socket, a named kernel object on macOS and Windows), with a lock inode check that fails closed.

A reviewer should hold the doc to recording these clearly, each with an owner and a preferred answer, not to resolving them.

## Implementation notes

- The record is `docs/decisions/w1q8a2bzc0-ecosystem-setup.md`, and
  `docs/decisions/lsp-client.md` gets one line under Q2. No code changed and no
  card was filed.
- Two places where the record departs from the spec's sketch:
  - **The tools index is a separate signed `tools.json`, not a key in
    `index.json`.** `Index` denies unknown keys (`crates/fe-registry/src/grammars.rs:89`),
    so a new key would make every shipped app refuse the whole index.
  - **A malformed or unknown-kind tool entry is skipped, not fatal.** That goes
    further than `PluginEntry`'s rule.
- Facts the design rests on:
  - Debug sessions run a second `LoginPath` (`crates/fe-workbench/src/debug_session/launch.rs:36-55`).
  - Plugins compile eagerly when the extension set is applied (`crates/fe-workbench/src/plugin_host.rs:288-308`),
    hence the lazy-activation card ES-17.
  - fe-net's fetch buffers the whole body (`crates/fe-net/src/grammar_fetch.rs:159-203`),
    hence ES-6.
- Components reused or named for reuse:
  - the grammar prompt's toast, factored into `install_offer.rs` (ES-12);
  - the operations list for progress;
  - `extension_install.rs`'s unpack limits, shared by ES-9;
  - the project consent record (T2314, ES-5);
  - `folder_markers::MarkerProbe` (ES-24);
  - the task runner, for toolchain-run installs (ES-26);
  - Extensions: Show Installed, for the tools list (ES-19).
- T2120's audit and the ruff spike card hadn't landed. §2 and §11 say so, and
  use the plugin stage-3 compile numbers instead.
- Review round 1 (`zwpgfn`), all six findings fixed in the record:
  - **F1** (§4.3): a program's whole in-root code set is hashed, bounded and
    fail-closed, at trust and at each launch. That's its dependency closure for
    node, Composer and bundler.
  - **F2** (§3.1): direnv runs on base + mise, with a failure table.
  - **F3** (§3.4): the effective environment is compared, outside a justified
    volatile set.
  - **F4** (§14): new cards ES-30 to ES-34 (pyrefly, the eslint spec, jdtls on
    Java, netcoredbg, rust-analyzer under Q7), and managed prettier in ES-23.
  - **F5** (§3.4): a per-root `Provisional`/`Final` state, plus the base
    layer's `Failed`.
  - **F6** (§3.2, ES-28): per-root generations; stale results are dropped.
  - ES-1 and ES-5 were split, into ES-28 and ES-29, to stay size m.
  - Q1 was settled: `DIRENV_WATCHES` is decoded.
- Review round 2 (F7, F8, and F1 not fixed): per-file records can't capture
  what project tools run, because it's open-ended (dynamic `require`, eslint
  plugins, direnv sources found only after the run).
  - §4.3 now contains them with a **write gate**:
    - project-local programs, servers marked `loads_project_code`, and the
      mise/direnv layer run only from trust until any `fs.write:workspace`
      grant;
    - then again only after the user allows them;
    - a closed gate is the terminal `Withheld` state.
  - The T2314 record stays for entry programs, with every answer state
    terminal (F8).
  - New cards: ES-29 (the gate) and ES-35 (`loads_project_code`, tsls's
    tsserver path). ES-5 is the record only. The code-set hashing and
    env-input records are gone.
