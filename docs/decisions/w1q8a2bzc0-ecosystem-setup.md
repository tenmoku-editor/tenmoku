# Out-of-the-box setup for popular ecosystems

Source card T893 (Mac T2468). Researched 2026-12-10 against `452b436`.

## 1. Status

**Proposed.** The lead brings this record to the user; no implementation card is
filed until the user rules on it. **No code changed:** this card writes this
record and a one-line pointer under Q2 in `docs/decisions/lsp-client.md`, and
nothing else.

**The request and the approval (2026-12-10).** The user asked:

> "What can we do to provide a seamless out of the box dev experience for popular
> ecosystems?"

The lead proposed five parts: the whole login environment, project-local tools in
trusted roots, wasm formatter and linter packs, signed native downloads, and
ecosystem packs with a Set up offer on first open. The user approved them:

> "Go with the approach. However, we can't wait on starting login shell for
> anything. It should be asynchronous in the background. Fast startup is one of
> our signature features."

**Approver:** the user, 2026-12-10.

**The startup rule.** Every part follows this rule, and §13 checks it: **nothing
on the startup path, and nothing on the main thread, waits for the login shell, a
project environment, a download or an install.** They run in the background.
Whatever needs them (language servers, debug adapters, runs and tasks,
formatters) starts when they arrive, or restarts if it started without them.

**Decisions this reverses**, by the user's approval above:

- **`lsp-client.md` Q2** (decided (a), "never install or bundle servers", on
  2026-10-06, `docs/decisions/lsp-client.md:1850-1867`) becomes **(b)**:
  download on demand into Tenmoku's data directory, with pinned versions and
  checksums. The pins live in the signed index (§5), not the app. Q2's text
  gets a one-line pointer to this record.
- **The debugger record's D14** (`docs/decisions/r1b9dw3g0g-debugger.md:536-561`,
  `:1736-1752`) is generalised in two ways:
  - **Pins move out of the app.** D14 compiled each artifact's URL, size and
    SHA-256 into the app, in `extensions/debug-adapters/pack.toml`. That file
    never landed. Now one installer covers servers, adapters, runtimes and tools,
    and the pins live in the signed index (§5).
  - **js-debug becomes installable.** The record said "Not installed by Tenmoku:
    lldb-dap, delve and js-debug". js-debug is now installable (§6, §14 ES-15).
    lldb-dap stays the toolchain's: it comes with LLVM or Xcode. delve stays the
    Go toolchain's, through the toolchain-run install in §12.
  - **Where installs go.** D14 installed adapters as `tenmoku.debug_<name>` user
    extensions. They go into the managed tools directory instead (§7).
  - **What happens to the cards.** T1860 is superseded and T1867 is rescoped
    (§14).

**Decision.** This record is proposed with the five parts as approved. It
reverses Q2 and D14 as listed above, and makes the startup rule a criterion of
every card in §14.

## 2. Today

This is what a fresh install does with each project kind. It assumes a trusted
folder and no settings. Servers start only in trusted folders
(`crates/fe-workbench/src/trust.rs:1-13`).

### 2.1 How commands are found, and what's shown when they aren't

| Project | Language server | When it's missing | Formatter | Debugger |
|---|---|---|---|---|
| Rust (`Cargo.toml`) | `rust-analyzer`, a bare command (`crates/fe-lsp/src/registry.rs:42-47`) | "rust-analyzer not found". The spec has no `install` hint (`registry.rs:42-47`, `crates/fe-lsp/src/server.rs:865-880`). With rustup but without the component, `~/.cargo/bin/rust-analyzer` is rustup's proxy: it's found, then the server stops with rustup's own error | rust-analyzer's (rustfmt), only on request: `editor.format_on_save` is `false` (`crates/fe-config/src/settings.rs:1276`, `:1749`) | lldb-dap, else codelldb, found on the login PATH (`crates/fe-dap/src/registry/builtin.rs:40-54`). Hints are text only (`crates/fe-dap/l10n/en-US/debug.ftl:51-52`) |
| Python (`pyproject.toml` and the rest of `PYTHON_MARKERS`, `registry.rs:282`) | pyrefly by default (`registry.rs:53-57`), looked for first in the project's `.venv`/`venv` bin (`crates/fe-lsp/src/launcher.rs:469-496`, `crates/fe-lsp/src/python_env.rs`) | "pyrefly not found on PATH, and <root> has no Python environment (.venv or venv); install it with pip install pyrefly" (`crates/fe-lsp/l10n/en-US/fe-lsp.ftl:57-62`). ruff runs only if found, and says nothing when it isn't (`registry.rs:70-80`) | ruff server's formatting if ruff happens to be installed; otherwise only `[formatters.python]` from the user | debugpy in the project's Python. When it's missing, the hint says `pip install debugpy` (`debug.ftl:53`) |
| JS/TS (`package.json`, `tsconfig.json`, `jsconfig.json`, `registry.rs:32`) | typescript-language-server (`registry.rs:83-93`), or `tsc --lsp` by `lsp.typescript_server` (`registry.rs:322-329`) | "typescript-language-server not found", with no hint. A missing add-on (css-variables) gets one toast naming its npm package (`crates/fe-workbench/src/lsp.rs:2283-2300`, `crates/fe-lsp/src/manager.rs:1561-1572`) | prettier and the rest only through `[formatters.<language>]`, looked up on the login PATH. `node_modules/.bin` is deliberately skipped (`crates/fe-workbench/src/external_format.rs:44-51`, `launcher.rs:733-741`, `:790-796`). There is no eslint server | none: js-debug has no spec. It "waits for multi-session support" (`builtin.rs:14`, `crates/fe-dap/src/tests/registry.rs:439-441`), although `startDebugging` has since landed (`crates/fe-dap/src/session/actor.rs:1181-1182`) |
| Go (`go.mod`, `go.work`) | `gopls` (`registry.rs:97-103`) | "gopls not found", with no hint | gopls's (gofmt), only on request | delve. When it's missing, the hint says `go install …/dlv@latest` (`debug.ftl:54`) |

When no server runs, navigation stays search-based (`lsp-client.md` Q2 (a)).
Nothing offers to install anything except a grammar, through the grammar prompt
(`crates/fe-workbench/src/grammar_prompt.rs:1-8`).

### 2.2 Where the login shell runs, and what waits for it

- **What runs, and when.** `LoginPath` runs `<shell> -l -c 'printf "%s\n" "$PATH" >> "$FASTEDIT_LOGIN_PATH_FILE"'`
  (`launcher.rs:626`, `:900-933`). It runs lazily, the first time anyone asks
  (`OnceLock`, `launcher.rs:697-716`). It's given `LOGIN_SHELL_TIMEOUT` = 2 s
  (`launcher.rs:621`).
- **Who waits.** The shell runs on a thread of its own. The **caller** still
  blocks on `recv_timeout` for up to 2 s (`launcher.rs:870-886`). If it fails
  or is too slow, Tenmoku's own `PATH` is used. For a Dock launch that's
  `/usr/bin:/bin:/usr/sbin:/sbin`.
- **What it captures.** It captures `PATH` only. `-l -c` is a non-interactive
  login shell, so `.zshrc` isn't read. nvm, pyenv or mise activated there are
  missed. `JAVA_HOME`, `GOPATH`, `DOTNET_ROOT` and the like never reach a
  server: only `PATH` is set on its process (`launcher.rs:531-537`,
  `crates/fe-host/src/process.rs:78-85`).
- **Windows** has no login shell. Commands are looked up on Tenmoku's own PATH
  (`launcher.rs:672-676`).
- **Who calls it.** None of these run on the main thread, by design. Each one's
  first use still waits up to 2 s:
  - Each language server's launch, on that server's thread
    (`launcher.rs:508-535`, `manager.rs:1038-1075`).
  - The external formatter's first run, which pays for the shell out of its own
    `timeout_ms` (`external_format.rs:47-51`, `:557`).
  - Runs and tasks, through `SystemLoginShell` (`crates/fe-workbench/src/run_process.rs:891-902`,
    `crates/fe-workbench/src/workbench.rs:116-125`).
  - AI agents' commands: `agent_command::login_path`, documented "call it off
    the main thread" (`crates/fe-workbench/src/agent_command.rs:91-99`).
  - Consent checks, which resolve a command "blocking, off the main thread"
    (`crates/fe-workbench/src/lsp_consent.rs:1285-1305`,
    `lsp_project_consent.rs:234`, `lsp_project_consent/run_files.rs:187-197`).
  - Debug sessions. They run their **own second** `LoginPath`
    (`crates/fe-workbench/src/debug_session/launch.rs:36-55`), so a debug session
    runs the shell again. It's resolved on `background_spawn`
    (`crates/fe-workbench/src/debug_session.rs:1693-1699`).
- **There is no per-project environment.** Nothing runs mise or direnv. The only
  per-project layer is a Python server's virtualenv (`python_env.rs`;
  `docs/decisions/ezve8a441s-python-env.md`).
- **Remote windows** run no programs on the host yet. `RemoteHost::login_path` is
  `None` (`crates/fe-remote-client/src/remote/mod.rs:70-83`).

T2120's audit (`xv8h6aqmft-first-five-minutes.md`) hasn't landed. When it
does, its gap list reorders the phases in §14 if it disagrees.

**Decision.** These findings are the baseline. The gaps that matter most, in
order:

1. Servers that are missing with no Install (all four ecosystems).
2. The environment is PATH only, captured late and twice.
3. `node_modules/.bin` is never used, even in a trusted root.
4. No formatter works out of the box for Python or JS/TS.

## 3. Environment

### 3.1 Two layers

- **The base layer** is the user's whole login environment. The env cards filed
  with this one capture it in the background with an interactive login shell, so
  `.zshrc` counts. They save the last capture, and start servers, runs and
  adapters at once from it. This record doesn't redesign that capture; it builds
  on its interface. The interface it relies on:
  - `Environment::current() -> Arc<EnvSnapshot>`, which **never blocks**. It
    answers the saved capture, or Tenmoku's own environment before any capture
    exists.
  - A generation number, and an event when a fresh capture lands.
- **The project layer** is per trusted root, on top of the base:
  - **mise**, when the root has `.mise.toml`, `mise.toml`, `.tool-versions`,
    `mise.local.toml`, `.mise/config.toml` or `.config/mise.toml`, and `mise` is
    found on the base layer's PATH. It runs `mise env --json`.
  - **direnv**, when the root has `.envrc` and `direnv` is found. It runs
    `direnv export json`.

  **They run in sequence, each on the result of the one before**, as the shell
  hooks compose them. Each runs with the root as its working directory.

  1. **mise** runs with the base snapshot as its environment. Its output, a JSON
     map of variables to set, is applied to the base, giving *base + mise*.
  2. **direnv** then runs with *base + mise* as its environment, not the base.
     So the `PATH` it exports already holds mise's entries. Its output marks
     variables to set, and removals as `null`, and is applied to *base + mise*.

  direnv goes last because an `.envrc` may itself `use mise`, and its shell hook
  runs last in the common setup.

  **When a step fails** (an error, a timeout, or "blocked"/"untrusted"), what came
  before it is kept and the next step still runs:

  | mise | direnv | The root's snapshot |
  |---|---|---|
  | ok | ok | base + mise + direnv, direnv computed on base + mise |
  | failed | ok | base + direnv, direnv computed on base |
  | ok | failed | base + mise |
  | failed | failed | base |

  A step that doesn't apply (no config file, or no program) counts as ok, with
  an empty map.

### 3.2 Rules for the project layer

- **Trusted roots only.** An untrusted root gets no project layer. `.envrc` is
  shell code, and a `mise.toml` can template and run commands.
- **Never allow on the user's behalf.** Tenmoku never runs `direnv allow` or
  `mise trust` itself, and never sets an environment variable that skips
  their checks.
  - When direnv reports the `.envrc` blocked, or mise reports the config
    untrusted, the root keeps the base layer.
  - One notification-inbox entry says so, once per root and file hash: "direnv:
    .envrc isn't allowed. Run `direnv allow` in a terminal to use it." It has an
    Open Terminal Here action.
- **Background only.** Each run is on a background thread, with a 10 s timeout,
  and is killed after that. A failure keeps the base layer and logs why. One
  inbox entry per root reports a non-zero exit, with stderr's last line.
- **Caching.** The result is cached per root. The key is:
  - the base generation;
  - each env file's path, size, mtime and SHA-256;
  - the resolved `mise`/`direnv` program and its mtime.

  It's kept in memory per process, and saved to `<state>/environment/project-<sha256 of the canonical root>.json`,
  so the next launch starts with it. That file follows the env cards'
  rules for the saved base capture: mode `0600`, under the per-user state
  directory, cleared by their Forget command.
- **Invalidation.** The layer runs again in the background when:
  - the root's watcher reports a change to any env file above, or to `.env`
    (direnv's `dotenv`);
  - a file direnv says it watches changes. After each run, Tenmoku decodes the
    `DIRENV_WATCHES` that `direnv export json` returns (base64 of zlib'd JSON)
    and watches each file it lists: a sourced file, a parent `.envrc`, a
    `watch_file`, or what `use mise` reads;
  - a new base generation lands;
  - the user runs **Reload Project Environment**.
- **The project layer runs only behind the root's write gate (§4.3).** The
  `.envrc`, a `mise.toml` and whatever they source or template are in-root code
  that runs. The set of files can't be known before the run: direnv reports
  `DIRENV_WATCHES` only afterwards. So no per-file record guards them.
  - The gate opens at trust. Any `fs.write:workspace` grant closes it, until
    the user allows project tools again. What happens when the gate reopens,
    or while a run is in flight as a grant arrives, is open (Q8 to Q10, §9).
  - The user's own edits, including a new sourced script, are the user's acts,
    and run as they would in a terminal. direnv still asks for its own allow
    when `.envrc` changes.
  - While the gate is closed, the layer is `Withheld` and the root uses the base
    layer.
  - `DIRENV_WATCHES` is used only to know when to run again.
- **Each root's resolution has a generation, and only the current one is
  published.**
  - The generation is the tuple (trust epoch, base generation, input key, a
    sequence number). The input key is the cache key above.
  - Starting a run for a newer generation cancels the older run: its process
    group is killed, as the login shell's is (`launcher.rs:900-933`).
  - A result is applied only if its generation is still the root's current
    one. Anything else is dropped unseen, so a slow earlier run that finishes
    late can't overwrite a newer snapshot or restart servers.
  - **Untrusting the root** bumps the trust epoch. That cancels a run in flight,
    discards its result, drops the layer from memory and deletes its saved
    file. The root's servers stop, as untrusting stops them today.

### 3.3 Who gets the root's environment

| Consumer | Gets the root's environment | When it changes |
|---|---|---|
| Language servers | yes: command lookup and process env | restart once, if affected (§3.4) |
| Debug adapters, and the debuggee's env | yes | a running session is never restarted. The next launch uses the new one |
| Runs and tasks (`run_process.rs`, `task_run.rs`) | yes | a running one is never restarted. The next run uses it |
| External formatters (`external_format.rs`) | yes | per run, so the next run uses it |
| Notebook kernels (`crates/fe-workbench/src/notebook_kernel.rs:630`) | yes | not restarted, because state would be lost. The kernel's status shows "environment changed: restart to use it" |
| AI agents' commands (`agent_command.rs`) | yes | the next command uses it |
| Wasm packs | no: they get no environment | — |
| Terminals | **no** | — |

**Why terminals don't get it.** A terminal runs the user's own interactive shell
(`crates/fe-terminal/src/profiles.rs:93-95`), and its own mise or direnv hooks
build the same environment. Injecting ours would apply the layers twice, and
would stop `cd` from unloading them.

### 3.4 The restart rule

This is the restart card, ES-3 in §14.

**What's compared.** Each launch records the **effective environment** it
started with: the exact map its process was given, after the spec's own `env`
and a Python environment's `PATH` and `VIRTUAL_ENV` were applied
(`launcher.rs:531-545`). A newer snapshot is turned into the map the same launch
would get now. **The server is affected when either:**

- its command resolves to a different file (path, or file identity: device,
  inode, size and mtime), or
- the two maps differ in any variable outside the volatile set below. Added,
  removed and changed variables all count. So a changed `SSL_CERT_FILE` or
  `HTTP_PROXY` restarts a server as surely as a changed `PATH`.

**The volatile set** is compared nowhere. It holds variables that describe the
capturing shell process or a tool's own bookkeeping, not the user's
configuration, and that differ between two captures of an unchanged setup:

| Variable | Why it's volatile |
|---|---|
| `_` | the shell's last argument: the capture command itself |
| `SHLVL` | the capturing shell's nesting depth |
| `PWD`, `OLDPWD` | the capturing shell's working directories. A server's working directory is its root, set separately |
| `DIRENV_DIFF`, `DIRENV_WATCHES`, `DIRENV_DIR`, `DIRENV_FILE` | direnv's own state. It encodes the other variables' change, which is compared directly, plus file mtimes |
| `__MISE_DIFF`, `__MISE_SESSION`, `__MISE_ORIG_PATH`, `__MISE_WATCH` | mise's own state, likewise |
| the capture's own file variable (as `FASTEDIT_LOGIN_PATH_FILE`, `launcher.rs:630`) | a fresh temp path each capture |

Nothing else is volatile. `SSH_AUTH_SOCK` and `TERM_SESSION_ID` stay compared.
They change only when Tenmoku itself is launched from a new session, and a
server that fetches over ssh (gopls fetching modules) needs the live socket.

**What an affected language server does.** It restarts **once, quietly**: no
toast, and a log line naming what changed. It goes through the manager's
existing restart (`manager.rs`; the restart command,
`crates/fe-workbench/src/lsp.rs`). Open documents are kept and re-sent on the
new session's `didOpen`, as a restart does today.

**A not-found is reported only on a final resolution.** Each root has a
resolution state, `Provisional` or `Final`. It's `Final` once every layer that
applies to the root has reached a terminal state for the current generation
(§3.2):

| Layer | Terminal states | Not terminal |
|---|---|---|
| Base | `Fresh` (captured); `Failed` (error or timeout). Then the provisional snapshot is kept and an inbox entry says "Couldn't read your login environment: <why>. Using <the saved one / Tenmoku's own>." | not yet captured this launch |
| mise | `Done`, `Failed`, `TimedOut`, `Untrusted`, `NotApplicable`, `Withheld` (the root's write gate is closed, §4.3) | running |
| direnv | `Done`, `Failed`, `TimedOut`, `Blocked`, `NotApplicable`, `Withheld` | running, or waiting for mise |

**While a root is `Provisional`**, a server whose command isn't found:

- **stays `Starting`**, and says nothing;
- is resolved again on **each** snapshot published for its root, base or
  project.

**When the root turns `Final`**, the server is resolved once more. Only then
does it report "not found" and offer an install (§10). Set up's "what's
missing" (§12) waits for `Final` the same way.

A layer that later runs again (a changed `.envrc`) takes the root back to
`Provisional` for that generation. A server already reported missing is resolved
again when the root is `Final` again, and starts if found. So a server that
mise or direnv supplies is never offered for install while its layer is still
running. Without this rule, a first launch from the Dock would flash "not found"
for servers that are about to be found.

**When the write gate changes** (§4.3):
- **It closes after `Final`.** The project layer becomes `Withheld` at once, a
  terminal state, so the root stays `Final` on the base layer. ES-3 restarts
  whatever the change affects, and a server that loses its project-local or
  mise-supplied command resolves again.
- **The user reopens it.** The root goes `Provisional` for a new generation, the
  layer runs, and the root turns `Final` again.

A `Withheld` root therefore never holds a server in `Starting` or holds back Set
up.

**Remote windows.** The remote host runs no programs yet. When tenmoku-server
gains process spawning, the base capture and the project layer run **on the
remote host**, by the server, with the same rules. Nothing from the local
machine's environment is sent to the remote.

**Decision.** The two layers are as above: mise, then direnv run on base + mise,
over the env cards' base capture, each failure keeping what came before it. The
project layer runs in trusted roots only, behind the root's write gate (§4.3), in
the background, and never allows on the user's behalf. It's cached and saved
per root, invalidated by the watcher (including `DIRENV_WATCHES` files) and by a
new base generation, and published only for the root's current generation.
Every program-running consumer gets it; terminals don't.

An affected language server (one whose command or effective environment changed
outside the volatile set) restarts once, quietly. Sessions, runs and kernels use
the new environment only next time. A not-found waits for the root's `Final`
resolution. On a remote window, both layers run on the remote host.

## 4. Project-local tools

### 4.1 Lookup order

A bare command at a trusted root is looked up in this order. Every entry is
absolute; relative `PATH` entries stay skipped (`launcher.rs:790-796`).

1. **The project's own programs** (§4.2), in a trusted root only.
2. **A Python server's environment bin**, as today (`python_env.rs`).
3. **The project layer's own entries:** the leading part of the root's
   effective `PATH` (§3.1), up to the first entry that also appears in the base
   layer's `PATH`. These are mise's or direnv's pinned toolchain.
4. **A managed tool, resolved by capability, not by `PATH`** (§4.4). The
   request names what it needs: a server spec's name, an adapter spec's name, or
   a formatter or linter language. The selected `ToolEntry` that `provides` it
   gives the whole invocation: program, runtime and arguments.
5. **The rest of the effective `PATH`**, in its own order.

The effective `PATH` is never rebuilt as "project entries + base PATH":

- **Removals.** An entry the project layer removed is never searched.
- **Replacements and reordering.** They're kept as the layer left them.
- **Appends.** Entries the layer appended after the base entries are in step 5,
  after the managed tool.
- **No project layer.** The effective `PATH` is the base layer's, so step 3 is
  empty and a managed tool comes first.
- **No shared entry.** If the effective `PATH` shares no entry with the base,
  all of it is step 3, so the managed tool comes last.

6. **Tenmoku's own `PATH`**, only while no capture exists, as today's fallback.

A managed tool beats the login PATH because it was installed by the user's click
for this purpose, and its version is the one the index pins. A project's pinned
tool, one the project layer prepends, beats both: the project chose it. When a managed tool shadows one on the
login PATH, the installed-tools list says "also on PATH: <path>" (§8).

### 4.2 Which servers and tools look where

| Directory | Who looks there | Notes |
|---|---|---|
| `<dir>/node_modules/.bin`, for each `<dir>` from the server's root up to the window's root | typescript-language-server, `tsc` (typescript-go), eslint's server, pyright, and external formatters `prettier`, `biome`, `eslint` | the nearest one wins, so a monorepo package's own pin counts. typescript-language-server also takes `<root>/node_modules/typescript/lib` as its tsserver, which it does by itself, behind the root's write gate (§4.3) |
| `<root>/vendor/bin` (Composer) | any server or formatter whose spec has `project_local = ["vendor"]`. No built-in spec does today. `[lsp.servers.*]` and `[formatters.*]` may set it | PHP has no built-in server. The lookup exists so a user's phpactor, php-cs-fixer or phpstan is found |
| `bundle exec` | a spec with `bundler = "<gem>"`, when `<root>/Gemfile.lock` lists that gem | it runs `bundle exec <command>`, with `bundle` from the environment. No built-in spec does today; ruby-lsp, rubocop and solargraph through settings |
| `.venv/bin`, `venv/bin` | Python servers, as today | unchanged (`python_env.rs`) |

The field is `ServerSpec::project_local`. It's set on the built-ins named above
and may be set in `[lsp.servers.<name>]` and `[formatters.<language>]`. A
project's `.tenmoku/settings.toml` can't set it: fe-config narrows the project
layer as `narrow_lsp` does.

### 4.3 Trust and consent for code under the root

**What has to be prevented.** Who can change in-root code after trust?

- **The user and their own tools:** an `npm install`, a `git pull`, an edit.
  Those are the user's own acts, the same as typing the command in a terminal.
  Trust covers them.
- **A sandboxed plugin holding `fs.write:workspace`.** That's the escalation
  T2243 closed for project settings (`d8cef88bd`): such a plugin must not get a
  program run by writing files Tenmoku runs.

**Why per-file records can't close it here.** Project-local tools and the project
environment run an **open-ended** set of in-root files:

- a Node package `require`s modules chosen at run time;
- eslint loads the project's config and its plugins;
- an `.envrc` can `source_env` any file;
- `mise` runs templates and tasks;
- bundler evaluates the `Gemfile`.

No record of "the files it runs" taken before the run can be complete. This card's
review showed that a dependency closure misses
dynamically loaded code, and that direnv's watch list is known only after
direnv has run. So containment comes from a **write gate**, not from a per-file
record.

#### The write gate

A trusted root's **project tools** are:

- the project-local programs of §4.2 (`node_modules/.bin`, `vendor/bin`,
  `bundle exec`), including anything they load;
- the project environment layer of §3 (mise and direnv).

They run only while that root's gate is **open**:

- **Open at trust.** Trusting a root opens its gate. Trusting consents to what is
  there, as T2314 has it.
- **Closed by a write grant.** Granting `fs.write:workspace` to any plugin closes
  the gate of every trusted root that grant reaches, which today is every
  trusted local root (`crates/fe-workbench/src/plugin_host.rs:1361-1369`).
  - So does finding such a grant already in place when a root is trusted.
  - The gate stays closed after the grant is revoked, because what the plugin
    wrote stays.
  - The closure is keyed to the grant, not to whether the plugin is loaded. A
    granted plugin can load at any moment.
- **Reopened only by the user.** **Allow Project Tools Again** reopens a closed
  gate. It's offered in the gate's inbox entry and in the trust menu
  (`workbench.manage_trust`, `crates/fe-workbench/src/trust.rs:467`).
  - It's per root.
  - It's recorded in the project consent record, with the set of write grants
    it was given under.
  - A new write grant closes the gate again.
  - Reopening while a grant is still active, and runs in flight when the gate
    closes, are open questions Q8 to Q10 (§9).
- **Gate state is stored** in the same consent file as the project records
  (`lsp_consent.rs:37-42`). It's checked before **every** project-local launch
  and every project-layer run.

**While a root's gate is closed:**

- Project-local lookup is skipped. §4.1 goes on to a managed tool and the login
  `PATH`.
- The project environment layer is **`Withheld`**, a terminal state (§3.4).
  Every consumer gets the base layer.
- One inbox entry per root says why, naming the plugin that holds the grant. It
  offers Allow Project Tools Again and Show Plugin, where the grant can be
  revoked.
- **Servers that load project code by themselves** follow the gate too, though
  their command isn't project-local. They're marked by a new spec field,
  `ServerSpec::loads_project_code`:
  - **The eslint server** (ES-31) loads the project's `eslint` library, config
    and plugins from `node_modules`. With the gate closed it doesn't start, and
    its status says why.
  - **typescript-language-server** picks the workspace's
    `node_modules/typescript` as its tsserver by itself. With the gate closed,
    it's started with `initializationOptions.tsserver.path` set to the
    managed bundle's or its own bundled typescript.
  - A `[lsp.servers.<name>]` may set the field. A spec that sets it is treated
    like a project-local program for the gate.
- **The grant-time warning** for `fs.write` (`kiln/crates/kiln-plugin/src/warnings.rs:69`)
  adds that project tools in trusted folders will stop until allowed again.

**What the gate doesn't change.** Built-in servers on the login PATH, managed
tools and `.venv` servers (T2314's own record) are unaffected. So is a globally
installed formatter reading the project's config, as today.

**In-app AI agents** act for the user. Their writes and commands go through the
user's approvals, and they can already run commands in the root. So they don't
close the gate.

#### The record (T2314's rule)

Inside an open gate, each project-local program is still recorded at trust and
asked about when it changes, as T2314 does for in-root environments.

- **At trust**, or on the first trusted read with no record, the project consent
  record (`lsp_project_consent.rs:10-20`, `:575-634`) records each project-local
  program a server, formatter or adapter would run:
  - its resolved path;
  - its canonical target (`node_modules/.bin/x` is a link or shim to a script);
  - that entry script's SHA-256.

  `run_files.rs` already names node entry points (`lsp_project_consent/run_files.rs:1-17`).
- **A new or changed program is pending.** The project prompt
  (`lsp_consent_prompt.rs`) asks before it runs, naming the package and its old
  and new versions from its `package.json`. One prompt per root covers
  everything that changed, so an `npm install` gives at most one prompt.
- **Every answer state is terminal for resolution.** None of them holds the root
  `Provisional` (§3.4):

  | State | What runs | What the server reports |
  |---|---|---|
  | Pending (not answered yet, or the prompt dismissed) | the next source in §4.1 | if there's none, "waiting for your answer about <program>". It isn't "not found", and Set up doesn't count it as missing, since the project provides it |
  | Declined | the next source; not asked again until the program changes, as `lsp_consent` remembers declines (`lsp_consent.rs:37-42`) | if there's none, "not found", with an install offer |
  | Allowed | the project's program | as usual |

- **A folder trusted only through an ancestor** gets an empty record, so every
  program asks, as today (`lsp_project_consent.rs:21-25`).
- **Untrusting** drops the records and the gate state (`lsp_project_consent.rs:837`).

The record makes what runs visible, and keeps T2314's rule. The gate is what
contains code that a sandboxed writer could change.

### 4.4 Resolving a managed tool

No directory of managed programs goes on any `PATH`. Installed programs sit at
whatever path their archive uses under `<state>/tools/<id>/<version>/`, and some
are scripts that need a runtime. So step 4 above is a lookup in the installed
set, not a directory search:

1. **Find the entry.** What is asked for decides how it's found.
   - **A server or adapter** asks by its spec name. The installed entry whose
     `provides.servers` or `provides.adapters` names it is used. ES-8's build
     refuses an index where two entries provide the same server or adapter.
     If two installed entries still do, neither is used, and the status says
     so.
   - **A formatter or linter is never picked by language here.** §11.3's
     precedence (ES-23) first chooses one specific formatter, using the
     project's config. §11.5 decides which linters run, each on its own. Only
     then is each chosen tool's entry resolved by its id.
     `provides.formatters` and `provides.linters` only say which languages an
     entry is offered for (Install and Set up).
   - **A runtime** is found as §6 says. A managed Node is the entry with id
     `node`, not something resolved by `provides`.
   - **Version and target.** The selected version in `installed.toml` (§7) is
     used. Its target is the current `<os>-<arch>`, else `any`. No emulated
     target is used (darwin-x64 under Rosetta, windows-x64 on Arm). With
     neither, the tool isn't offered.
   - **Settings.** Only a built-in's own default is resolved this way. A user's
     `[lsp.servers.<name>] command`, or `[formatters]` entry, is looked up by
     `PATH` as written (§9).
2. **Route by kind.**
   - **`wasm-plugin`** is never executed. The plugin host loads
     `<install>/<program>` as a plugin, with the entry's `capabilities` and
     lazy activation (ES-17). Its formatting and lint results go through the
     plugin APIs (§11.4).
   - **`native`** becomes a command line (§5.2):
     - **No runtime:** `<install>/<program> <entry args> <target args> <spec args>`.
     - **A runtime:** `<runtime executable> <runtime args> <install>/<program>
       <entry args> <target args> <spec args>`.
     - `program` is the target's own when it has one, otherwise the entry's.
     - `{install}` and `{data}` in any argument are replaced by the version
       directory and its writable data directory (§7).
     - "Spec args" are the server or adapter spec's arguments, or for a
       formatter, its built-in formatter definition's.
3. **Check before launching.**
   - The program, with symlinks resolved, must be a regular file inside
     `<install>`. §7.1 keeps only relative links that stay inside the tree.
   - A runtime must be found and meet `min_version`.
   - If either fails, the tool is **unavailable**, with the reason in the
     status, and lookup goes on to step 5 of §4.1. A script is never run
     without its runtime, and a native program never through a shell.
4. **Hand it to the launcher whole.** The launcher gets a program path and an
   argument list, never a bare name to search for.

Section 5.3 works through codelldb (a per-target program) and jdtls (a runtime
with arguments before the program).

**Decision.** The lookup order is as in §4.1, with project-local first in trusted
roots only. A managed tool is resolved by capability through its selected
`ToolEntry` to a whole invocation (§4.4), never through a `PATH` directory. `node_modules/.bin` is used by the JS/TS tools above; `vendor/bin` and
`bundle exec` are opt-in per spec.

Project tools (project-local programs and the mise/direnv layer) run only while
the root's write gate is open: from trust until any plugin is granted
`fs.write:workspace`, then again only after the user allows them. That covers
dynamically loaded code and sourced files, whatever they are, until the gate is
reopened. Reopening and in-flight runs are open questions Q8 to Q10, with
preferred fail-closed answers (§9).

Inside the gate, each program's entry is recorded at trust and asked about when
it changes. Every answer state is terminal, so no root waits on a prompt.
Whether a lockfile-driven change should still ask is open question **Q2**.

## 5. Tools index schema

### 5.1 Where it lives

The index is a **new signed file, `tools.json`**, with `tools.json.sig`. It's
published beside `index.json` in the same `index` release of
`tenmoku-editor/registry`. It's signed with the same Ed25519 key
(`extensions/grammars/registry.toml:23`, `crates/fe-registry/src/signing.rs`),
by the same workflow (`.github/workflows/grammars.yml`).

**Why not a key in `index.json`.** `Index` denies unknown keys
(`crates/fe-registry/src/grammars.rs:88-108`). A `tools` key would make every
shipped app refuse the whole grammar and plugin index, as v0.2.2 to v0.2.5 refuse
`plugins` (`docs/release/plugin-registry.md:199-209`).

**How the app reads it.** It's fetched, verified and cached as `index.json` is
(`crates/fastedit/src/grammar_registry.rs:650-720`):

- the signature first, then the body;
- `serial` must not go backwards. It has its own floor, `<state>/registry.tools-serial`;
- the cache is `<state>/registry/tools.json`;
- the size limit is 4 MiB;
- it's refreshed in the background when 24 h old. It's off for `--perf`,
  `--wait`, tests, and with `update.automatic_checks` off.

### 5.2 Schema

```text
tools.json
  schema: 1                    an app refuses a schema it doesn't know, before typing it
  serial: u64                  CI sets it to HEAD's committer time; an app refuses an older one
  tools: { <id>: ToolEntry }   key == entry id
  (unknown top-level keys are ignored)

ToolEntry
  id, name, version: String
  license: String              SPDX expression
  homepage: String
  kind: "wasm-plugin" | "native"
  source: "upstream" | "built"     fetched as upstream publishes it, or built by us from pinned sources
  source_ref: String           upstream release page, or for "built" the recipe path in this repo
  provides:                    what it gives; each list may be empty
    servers:    [String]       ServerSpec names it supplies the command of
    adapters:   [String]       AdapterSpec names
    formatters: [String]       fe-syntax language names
    linters:    [String]       fe-syntax language names
  runtime: Option<Runtime>     { name: "node" | "java", min_version, args } or none; §6. The
                               runtime is the environment's (java: JAVA_HOME, then PATH);
                               only Node also has a managed fallback.
                               args: [String], put between the runtime executable and
                               program (JVM flags, then "-jar")
  program: String              what runs, relative to the install dir; for a runtime,
                               the script or jar the runtime runs. A target may override it
  args: [String]               after program, before the target's args and the spec's own
                               (e.g. "--stdio" is the spec's)
  keep: [String]               globs of archive paths to keep; empty keeps everything
  strip: String                a leading archive directory removed from every kept path ("package/")
  capabilities: [String]       wasm-plugin only, as PluginEntry's
  api_minor: u32               wasm-plugin only, as PluginEntry's
  min_app: Option<String>      oldest Tenmoku that can use it; older apps list it as needing an update
  notice: String               path in the archive of the licence/NOTICE text shown in the list
  targets: { <target>: Target }
     <target> is "<os>-<arch>": linux-x64, linux-arm64, darwin-x64, darwin-arm64,
     windows-x64, windows-arm64; or "any" for a platform-free archive (wasm, a JS bundle)

Target
  url: String                  absolute https URL, on a host in the app's compiled-in grant list
  file: String                 plain file name, used for staging
  format: "tar.gz" | "tar.xz" | "zip" | "vsix" | "whl" | "gz"
                               ("gz" is one gzipped file, as rust-analyzer releases ship;
                               it unpacks to `program`)
  sha256: String               64 lowercase hex, of the archive
  size: u64                    archive bytes
  entries: u32                 archive entry count
  unpacked: u64                total bytes of the kept, unpacked files
  program: Option<String>      this target's program, replacing the entry's
                               (codelldb.exe on windows-*)
  args: [String]               this target's own args, after the entry's (jdtls's
                               -configuration {data}/config)
  data_seed: Option<String>    a kept directory copied into {data} once, before the
                               first launch (jdtls's config_<os>)

Required, and defaults for everything else:
  ToolEntry required: id, name, version, license, homepage, kind, source, source_ref,
                      provides, program, notice, targets (at least one)
  Target required:    url, file, format, sha256, size, entries, unpacked
  wasm-plugin also:   api_minor
  defaults:           every list ([String]: provides' lists, args, runtime.args,
                      target args, keep, capabilities) is empty when omitted;
                      every Option (runtime, min_app, target program, data_seed)
                      is none; strip is ""
  only native:        runtime, args, and a target's program, args and data_seed;
                      a wasm-plugin entry with any of them is malformed
  only wasm-plugin:   capabilities, api_minor; a native entry with them is malformed
  a missing required key, or a key on the wrong kind, makes the entry malformed:
  it's dropped and logged, and the rest of the index is kept (below)

Invocation (§4.4):
  no runtime:  <install>/<program> <entry.args> <target.args> <spec args>
  runtime:     <runtime exe> <runtime.args> <install>/<program> <entry.args> <target.args> <spec args>
  program      = target.program, else entry.program
  {install}    = <state>/tools/<id>/<version>          (read-only)
  {data}       = <state>/tools/<id>/<version>.data      (writable, per user)
```

Each example below omits the lists and options it doesn't use, and parses
under these defaults. Every value in them is well formed (a 64-digit hex
`sha256`, an absolute `https` URL on a granted host), so ES-7 tests all four
exactly as written here.

**Unknown-key tolerance**, as `PluginEntry` has it
(`crates/fe-registry/src/plugins.rs:36-45`):

- `ToolEntry`, `Target`, `provides` and `Runtime` don't deny unknown keys.
  Serde drops them.
- **One step further than `PluginEntry`:**
  - **An unknown `kind`, `format`, runtime `name` or target string.** These are read as strings.
    The entry or target is kept, listed as "needs a newer Tenmoku", and offers
    no install.
  - **A malformed entry.** It's dropped with a log line, and the rest of the
    index is kept. `PluginEntry` fails the whole index here
    (`grammars.rs:194-196`, `:254-255`). That's harsh for a file where a new
    kind is the expected kind of change. The index is signed, so a malformed
    entry can only be our own mistake.

So an older app keeps every entry it understands.

**Hosts.** The app compiles in its download grants. They're the grammar grants
(`crates/fastedit/src/grammar_install.rs:43-47`: github.com,
objects.githubusercontent.com, release-assets.githubusercontent.com), plus
`nodejs.org`, `registry.npmjs.org`, `files.pythonhosted.org` and
`download.eclipse.org` (jdtls). A target on any
other host is listed as unavailable. So even a leaked index key can't send the
app to an arbitrary host. The hash already pins the bytes.

**Size caps**, checked at parse and enforced at the read:

| Kind | Archive | Unpacked | Entries |
|---|---|---|---|
| wasm-plugin | 64 MiB (`MAX_ARCHIVE_BYTES`, `plugins.rs:26`) | 64 MiB (`crates/fe-workbench/src/extension_install.rs:78`) | 10,000 (`plugins.rs:29`) |
| native | **256 MiB** | **1 GiB** | **100,000** |

The native caps fit the largest planned artifact with room to spare. That's a
managed Node of about 30 MB compressed and a few thousand entries, or a codelldb
`.vsix` of tens of MB. They still refuse a runaway archive.

### 5.3 Worked examples

The `sha256`, `size`, `entries` and `unpacked` values below are illustrative.
The workflow (§14, ES-8) writes the real ones from the files it publishes.

**typescript-language-server.** It's built by us: a bundle of
typescript-language-server 6.0.1 and typescript 6.0.3 installed from a checked-in
lockfile. Those are the versions `tools/lsp/package.json` pins and §6.2 of
`lsp-client.md` explains (TS 7 ships no `tsserver.js`). It's platform-free and
runs on Node.

```json
"typescript-language-server": {
  "id": "typescript-language-server",
  "name": "TypeScript language server",
  "version": "6.0.1+ts6.0.3",
  "license": "Apache-2.0",
  "homepage": "https://github.com/typescript-language-server/typescript-language-server",
  "kind": "native",
  "source": "built",
  "source_ref": "extensions/tools/typescript-language-server/package-lock.json",
  "provides": { "servers": ["typescript-language-server"], "adapters": [], "formatters": [], "linters": [] },
  "runtime": { "name": "node", "min_version": "20.0.0" },
  "program": "node_modules/typescript-language-server/lib/cli.mjs",
  "args": [],
  "keep": ["node_modules/**", "NOTICE.md"],
  "strip": "",
  "min_app": "0.4.0-preview.6",
  "notice": "NOTICE.md",
  "targets": {
    "any": {
      "url": "https://github.com/tenmoku-editor/registry/releases/download/typescript-language-server-3f9a0c1d2e4b5a69/typescript-language-server-6.0.1.tar.gz",
      "file": "typescript-language-server-6.0.1.tar.gz",
      "format": "tar.gz",
      "sha256": "3f9a0c1d2e4b5a69c7d8e1f20a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d",
      "size": 9437184,
      "entries": 412,
      "unpacked": 41943040
    }
  }
}
```

**ruff.** It's a wasm pack built by us from ruff's crates at a pinned tag (§11).
It formats and lints Python.

```json
"ruff": {
  "id": "ruff",
  "name": "Ruff (format and lint Python)",
  "version": "0.17.5",
  "license": "MIT",
  "homepage": "https://github.com/astral-sh/ruff",
  "kind": "wasm-plugin",
  "source": "built",
  "source_ref": "extensions/plugins/ruff/Cargo.lock",
  "provides": { "servers": [], "adapters": [], "formatters": ["python"], "linters": ["python"] },
  "program": "ruff.wasm",
  "keep": [],
  "strip": "",
  "capabilities": ["commands", "buffer.read", "buffer.write", "decorations", "fs.read:workspace"],
  "api_minor": 1,
  "min_app": "0.4.0-preview.6",
  "notice": "THIRD_PARTY.md",
  "targets": {
    "any": {
      "url": "https://github.com/tenmoku-editor/registry/releases/download/tenmoku.ruff-8c21d0e4b7a35f12/tenmoku.ruff-0.17.5.tar.gz",
      "file": "tenmoku.ruff-0.17.5.tar.gz",
      "format": "tar.gz",
      "sha256": "8c21d0e4b7a35f1290aa4c3e5d7f6b8a9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f",
      "size": 5242880,
      "entries": 5,
      "unpacked": 16777216
    }
  }
}
```

**codelldb: a per-target program.** It's fetched from upstream, and only the
adapter and LLDB are kept (`r1b9dw3g0g-debugger.md:551-554`). The Windows target
overrides `program` with the `.exe`:

```json
"codelldb": {
  "id": "codelldb", "name": "CodeLLDB", "version": "1.11.8", "license": "MIT",
  "homepage": "https://github.com/vadimcn/codelldb",
  "kind": "native", "source": "upstream",
  "source_ref": "https://github.com/vadimcn/codelldb/releases/tag/v1.11.8",
  "provides": { "servers": [], "adapters": ["codelldb"], "formatters": [], "linters": [] },
  "program": "adapter/codelldb",
  "keep": ["extension/adapter/**", "extension/lldb/**", "extension/LICENSE"],
  "strip": "extension/",
  "notice": "LICENSE",
  "targets": {
    "linux-x64":    { "url": "https://github.com/vadimcn/codelldb/releases/download/v1.11.8/codelldb-linux-x64.vsix",
                      "file": "codelldb-linux-x64.vsix", "format": "vsix",
                      "sha256": "69cfa0b267dbbc43fba2c3cdd6bc2b44937997693d4056a0c2ab064e363673df", "size": 41943040, "entries": 380, "unpacked": 125829120 },
    "darwin-arm64": { "url": "https://github.com/vadimcn/codelldb/releases/download/v1.11.8/codelldb-darwin-arm64.vsix",
                      "file": "codelldb-darwin-arm64.vsix", "format": "vsix",
                      "sha256": "cdc989b13971ae7409999003c6f943a6a6b18421fd921d78fa4aa0c3dc3e00f8", "size": 39845888, "entries": 360, "unpacked": 117440512 },
    "windows-x64":  { "url": "https://github.com/vadimcn/codelldb/releases/download/v1.11.8/codelldb-win32-x64.vsix",
                      "file": "codelldb-win32-x64.vsix", "format": "vsix",
                      "program": "adapter/codelldb.exe",
                      "sha256": "b28c30d1e2e4cf838386f360321834464d29ac50c5d869a51fbf631f7bc5ff93", "size": 44040192, "entries": 410, "unpacked": 134217728 }
  }
}
```

Invocations:

- linux-x64: `<install>/adapter/codelldb <adapter spec args>`.
- windows-x64: `<install>\adapter\codelldb.exe <adapter spec args>`.

**jdtls: a runtime with arguments before the program.** It's the upstream
Eclipse tarball (EPL-2.0), run on the environment's Java 21 (§6). The JVM flags
and `-jar` are the runtime's args. The launcher jar is the program, and each
target seeds its own writable configuration. One platform-free tarball serves
all three targets, which differ only in their seed. The launcher jar's version in
`program` and the build stamp in the URL are illustrative; the workflow writes
the ones of the pinned tarball.

```json
"jdtls": {
  "id": "jdtls", "name": "Eclipse JDT Language Server", "version": "1.50.0", "license": "EPL-2.0",
  "homepage": "https://github.com/eclipse-jdtls/eclipse.jdt.ls",
  "kind": "native", "source": "upstream",
  "source_ref": "https://download.eclipse.org/jdtls/milestones/1.50.0/",
  "provides": { "servers": ["jdtls"], "adapters": [], "formatters": [], "linters": [] },
  "runtime": { "name": "java", "min_version": "21",
               "args": ["-Declipse.application=org.eclipse.jdt.ls.core.id1",
                        "-Dosgi.bundles.defaultStartLevel=4",
                        "-Declipse.product=org.eclipse.jdt.ls.core.product",
                        "-Xmx1G", "--add-modules=ALL-SYSTEM",
                        "--add-opens", "java.base/java.util=ALL-UNNAMED",
                        "--add-opens", "java.base/java.lang=ALL-UNNAMED",
                        "-jar"] },
  "program": "plugins/org.eclipse.equinox.launcher_1.7.0.v20250424-1814.jar",
  "args": [],
  "keep": ["plugins/**", "features/**", "config_*/**", "bin/**", "about.html"],
  "strip": "",
  "notice": "about.html",
  "targets": {
    "linux-x64":    { "url": "https://download.eclipse.org/jdtls/milestones/1.50.0/jdt-language-server-1.50.0-202509041425.tar.gz", "file": "jdtls-1.50.0.tar.gz", "format": "tar.gz",
                      "args": ["-configuration", "{data}/config"], "data_seed": "config_linux",
                      "sha256": "6250af9f69f3270075e31c5aba8553944dee68416ef8818bd0e087529ded64b1", "size": 52428800, "entries": 160, "unpacked": 62914560 },
    "darwin-arm64": { "url": "https://download.eclipse.org/jdtls/milestones/1.50.0/jdt-language-server-1.50.0-202509041425.tar.gz", "file": "jdtls-1.50.0.tar.gz", "format": "tar.gz",
                      "args": ["-configuration", "{data}/config"], "data_seed": "config_mac_arm",
                      "sha256": "6250af9f69f3270075e31c5aba8553944dee68416ef8818bd0e087529ded64b1", "size": 52428800, "entries": 160, "unpacked": 62914560 },
    "windows-x64":  { "url": "https://download.eclipse.org/jdtls/milestones/1.50.0/jdt-language-server-1.50.0-202509041425.tar.gz", "file": "jdtls-1.50.0.tar.gz", "format": "tar.gz",
                      "args": ["-configuration", "{data}\\config"], "data_seed": "config_win",
                      "sha256": "6250af9f69f3270075e31c5aba8553944dee68416ef8818bd0e087529ded64b1", "size": 52428800, "entries": 160, "unpacked": 62914560 }
  }
}
```

Invocation on linux-x64, after `config_linux` is copied into
`<state>/tools/jdtls/1.50.0.data/config` once:
`<java> -Declipse.application=… … -jar <install>/plugins/org.eclipse.equinox.launcher_….jar -configuration <state>/tools/jdtls/1.50.0.data/config <jdtls spec args>`.
The spec's own args add `-data <workspace>`, as today (`be32f275d`).

**Decision.** There's one `ToolEntry` schema for wasm packs and native tools, in a
separate signed `tools.json`. It has per-target URL, SHA-256, size, entry count,
unpacked size, and an optional program override, args and data seed. A runtime
carries its own args, placed before the program, so one entry describes
`codelldb.exe` and `java … -jar <launcher>` alike. Omitted lists default to empty and options
to none. Keys belong to one kind: runtime and arguments to `native`,
capabilities to `wasm-plugin`. It keeps `PluginEntry`'s unknown-key tolerance, and skips
unknown kinds and malformed entries rather than failing the index. Hosts come
from a compiled-in grant list. Native caps are 256 MiB archive, 1 GiB unpacked
and 100,000 entries. Wasm packs keep the plugin caps.

## 6. Node and other runtimes

typescript-language-server, the eslint server, prettier, pyright and js-debug run
on Node. Node is found in this order:

1. **The environment's Node:**
   - `node` resolved as §4.1 resolves any command: project layer, then base
     layer. So a project's `.nvmrc` with mise, or `.tool-versions`, picks it.
   - `node --version` is probed in the background, and cached by path, size and
     mtime.
   - It's used if it meets the entry's `runtime.min_version`.
2. **Otherwise, a managed Node:**
   - It's the `node` entry in the tools index: Node 24 LTS, the patch
     `tools/lsp/mise.toml` pins (24.21.0 today), from nodejs.org.
   - Its `sha256` is taken from Node's signed `SHASUMS256.txt` by the workflow.
   - Only `bin/node` (`node.exe`) and `LICENSE` are kept.
   - It's installed by the **same click** as the tool that needs it. The offer
     says so: "Install TypeScript language server and Node 24.21.0 (38 MB)".

**A managed Node is private.** It runs only the managed tools that name
`runtime = "node"`: `<managed node> <program> <args>`. It's never put on the
`PATH` of servers, runs, tasks or terminals, so it can't change what a project's
own scripts get.

**Other runtimes are the user's toolchain and aren't managed:**

- Python: debugpy runs in the project's interpreter
  (`r1b9dw3g0g-debugger.md:497-505`).
- Java: jdtls needs a JDK 21. A managed jdtls (§12) names `runtime = { name = "java",
  min_version = "21" }`. It runs on the environment's Java, found by `JAVA_HOME`
  and then `PATH`, and probed with `java -version` as Node is. When none fits,
  the offer says why and links the JDK installer instead of installing.
- Go: gopls and delve need Go anyway.
- .NET: csharp-ls and netcoredbg run on the .NET runtime.

When one is missing, its hint stays text, with a link to the official installer.
A managed JDK or .NET is open question **Q4**.

**Decision.** Both: the user's Node when it's new enough, else a private managed
Node, installed by the same click. No other runtime is managed.

## 7. Tools directory layout

```text
<state>/tools/                          state_dir(): $TENMOKU_STATE_DIR, $XDG_STATE_HOME/tenmoku,
                                        ~/.local/state/tenmoku (crates/fe-config/src/paths.rs:82-95)
  .lock                                 std File::lock: exclusive for install, select, uninstall, GC
  installed.toml                        id -> selected version, target, sha256, installed_at;
                                        written to a temp file and renamed, under .lock
  .staging/<id>-<version>-<pid>-<nanos>/
      download                          the archive, streamed in
      tree/                             unpacked, kept paths only
  <id>/<version>/                       complete; never written after the rename ({install})
      .tenmoku-tool.json                the ToolEntry as installed, and its target
      .in-use.lock                      held shared by each process running something from here
      …the kept files
  <id>/<version>.data/                  the tool's writable data ({data}): data_seed copied in
                                        once, before the first launch; removed with its version
```

There's no `bin/` of shims and nothing here goes on a `PATH`: a managed tool
is reached only through §4.4.

This is under the **state** directory, beside `extensions/`
(`kiln/crates/kiln-core/src/paths.rs:244`), not the cache. Clearing a cache must
not uninstall a language server.

### 7.1 Installing

1. **Download.** The archive streams to `download`. Its SHA-256 is computed as
   the bytes arrive, and the size cap is enforced at the read (`Content-Length`,
   then a running count). Today's grammar fetch buffers the whole body in memory
   (`crates/fe-net/src/grammar_fetch.rs:159-203`). That's fine at 64 MiB, not at
   256 MiB, so fe-net gets a to-file variant (ES-6).
2. **Check before unpacking.** A wrong size or hash deletes the staging directory
   and writes nothing else.
3. **Unpack** into `tree/`, keeping only the `keep` globs, under the entry and
   unpacked caps. The rules are `extension_install.rs`'s, shared rather than
   copied (`extension_install.rs:17-25`, `:74-81`): no absolute paths, no `..`,
   no hard links or special files.
   - **Symlinks** are allowed only when relative and resolving inside `tree/`.
     Node's tarball has `bin/npm -> ../lib/…`. `keep` drops those anyway.
4. **fsync** every file and directory, as `grammar_install.rs:545-552` does.
5. **Rename into place.** Under `.lock`, rename `tree/` to `<id>/<version>/`,
   update `installed.toml`, then release the lock.
   - `<id>/<version>/` is on the same file system as `.staging`.
   - An existing complete `<id>/<version>/` is kept. Another process got there
     first, and its hash matched the same index.

### 7.2 Concurrent windows and processes

- **Windows of one process** share one install task per `<id>@<version>`. A
  second click joins the first.
- **Processes.** Separate Tenmoku processes, or two users' apps on one account,
  serialise through `.lock`. The download happens outside the lock; only the
  rename and the `installed.toml` write hold it.
- **In-use tracking.** A launch takes `.in-use.lock` shared for as long as
  something it started from that version runs. The GC (§8) removes a version
  only after taking it exclusively with `try_lock`.

### 7.3 Permissions (the T1909 umask lesson)

Archive modes depend on whoever packed them. GNU tar under Git for Windows wrote
0700/0600 (`3c4ee1667`, Mac T1969). So modes come from neither the archive nor
the umask:

- each file is written `0644`;
- `0755` when the archive marks it executable, or it's the entry's `program`;
- directories are `0755`.

`extension_install.rs:1452-1465` mirrors read bits; this is stricter.

**Before running anything from `<state>/tools`**, Tenmoku checks that the tools
root and the `<id>/<version>` directory are:

- owned by the current user, and
- not group- or world-writable.

This is the plugin compile cache's rule (`kiln/crates/kiln-plugin/src/cache.rs:1-11`).
A directory that fails isn't run from, and the status says why.

**When a workspace overlaps the tools directory.** A user can open a root that
contains `<state>/tools`, such as their home directory, or one inside it, such as
an installed version. A plugin granted `fs.write:workspace` there can write
installed files as the same user, so the ownership and mode checks above would
still pass. Tenmoku can't take a subtree out of a WASI preopen, and nothing kept
on disk is beyond such a plugin's reach. So the separation fails closed, and
trusts nothing on disk afterwards:

- **Overlap.** A root overlaps when either canonical path contains the other:
  the root is an ancestor of `<state>/tools`, equals it, or lies inside it. The
  roots an active `fs.write:workspace` grant reaches are every trusted local
  root of an open window (`plugin_host.rs:1361-1369`).
- **Before the grant takes effect.** When a write grant, or a newly trusted or
  opened root, would make an overlapping root writable, these steps run first,
  as one step under the tools state's lock:
  1. new managed launches and installs are refused;
  2. every running process started from the tools directory (servers,
     adapters, pack hosts, a managed Node) is stopped, as on uninstall;
  3. every installed version is **purged**: `<state>/tools/<id>/` trees and
     `installed.toml` are deleted.

  Only then is the plugin's preopen made writable. If a process can't be
  stopped or a tree can't be deleted, the preopen stays read-only and the grant
  reports why.
- **While the overlap lasts,** nothing is run or installed from the tools
  directory, and the status says why: "Managed tools don't run while <plugin>
  can write <root>." §4.1 goes on to the login `PATH`.
- **When it ends** (revoked, or the root closed), the tools directory is purged
  again before anything is offered, so files the plugin left there are never
  run. Set up and the installed-tools list then offer **Reinstall**: a fresh
  download, hash-checked against the signed index (§8).
- **At startup**, before any plugin is loaded, the same overlap is computed from
  the recorded grants and trusted roots. If one overlaps, the tools directory is
  purged and stays empty while it lasts.
- **Nothing on disk is trusted across the boundary.** No marker, manifest or
  per-file record is relied on, since a plugin that can write the tools tree
  could forge any of them. Only the signed index and the archive hash it
  carries are trusted, and only for a fresh download.
- **Open edges.** A forged install left by a crash during an overlap, installs
  in flight when a grant arrives, and a plugin replacing the tools lock are
  open questions Q11 to Q13 (§9), owned by Mac T2470, with preferred
  fail-closed answers.
- **The limit.** A write grant on a root that contains the user's home
  directory also reaches their shell startup files and Tenmoku's own
  configuration and records. This rule keeps managed tools from becoming a
  path for such a plugin; it doesn't make that grant safe. The grant-time
  warning (`d8cef88bd`) says so.

### 7.4 macOS quarantine

fe-net writes files itself, not through Launch Services, so they normally carry
no `com.apple.quarantine`. Nothing in the app touches it today. If a file
arrives quarantined, from a future change to the bundle's
`LSFileQuarantineEnabled` or a sandbox, Tenmoku removes the attribute **only
from files unpacked from an archive whose hash it checked**. That's the debugger
record's rule (`r1b9dw3g0g-debugger.md:1268`), and it's tested on the Mac (ES-11).

### 7.5 Windows

- **No symlinks or shims.** The windows target's `program` names the `.exe`
  (codelldb, §5.3), or the script or jar a runtime runs.
- **Retries.** A rename refused by a scanner holding a new file is retried for
  up to 2 s, as `extension_install.rs:652-690` puts back on failure.
- **Deleting.** A version whose files are running can't be deleted. The GC skips
  it and tries again at the next launch.
- **Paths** stay short (`tools/<id>/<version>`) for `MAX_PATH`.
  typescript-language-server's `node_modules` tree is flattened by
  `npm ci --install-strategy=hoisted` at build.

**Decision.** Tools live under `<state>/tools/<id>/<version>`. Installs are
staged, hash-checked before unpacking, and renamed into place under a file lock.
Each version has an in-use lock. Modes are set explicitly, ownership is checked
before running, and quarantine is cleared only on checked files.

## 8. Update and uninstall

- **Offering an update.** When a refreshed `tools.json` lists a newer `version`
  for an installed id and this platform, one notification-inbox entry offers it:
  "Updates for 2 tools", with Update all and Show. Nothing updates without the
  click, and there's no automatic-update setting in this design.
- **Applying an update.**
  1. The new version installs **beside** the old one (§7.1).
  2. `installed.toml` switches to it.
  3. What runs from the old version restarts once, quietly, by ES-3's restart:
     language servers and idle adapters. A running debug session keeps the old
     one until it ends.
- **Removing old versions.** The GC runs on a background thread 30 s after
  launch, and after each install or uninstall. It removes:
  - every version that isn't selected and whose `.in-use.lock` it can take;
  - staging directories older than a day.
- **Uninstalling.**
  1. **Extensions: Show Installed** gains a **Tools** section
     (`crates/fe-workbench/src/extensions_picker.rs`, next to plugins,
     `plugin_manage.rs:512`). Each row shows name, version, licence, size, what
     it provides, and "also on PATH: <path>" if it shadows one. It has Update and
     Uninstall.
  2. Uninstall removes the id from `installed.toml` at once. Servers and
     adapters using it stop, with "uninstalled" as their status, and resolve
     again down §4.1's order.
  3. The directory goes at the next GC that can take its lock.
  4. A managed Node is removed when no installed tool needs it.

**Decision.** Updates are offered in the inbox and applied side by side on a
click, with affected servers restarting once. Old versions are removed by a
lock-checked background GC. Installed tools are listed and uninstalled in
Extensions: Show Installed.

## 9. Trust and consent

- **Nothing downloads without a click.**
  - The index (`tools.json`) is metadata, fetched as the grammar index is
    today.
  - Every archive download follows an Install, Set up or Update click.
- **Offered only for trusted roots.**
  - An Install offer comes from a server, adapter or formatter that a trusted
    local root needs. Untrusted roots start none (`trust.rs:1-13`).
  - Set up (§12) is offered only after the root's trust resolves to trusted.
  - The install itself is per user, not per project, because tools are global.
- **A managed tool is Tenmoku's, not the project's or an extension's.**
  - It's launched under a **built-in** spec, by its name, with the spec's
    arguments. `lsp_consent` doesn't apply: it binds extension-contributed specs
    (`lsp_consent.rs:8-14`, `:143-166`). Neither does `lsp_project_consent`,
    which binds a project's settings and in-root files
    (`lsp_project_consent.rs:1-8`).
  - Its integrity comes from the signed index and the hash checked at install,
    plus the ownership check before each run (§7.3).
  - **A plugin's `fs.write:workspace` reaches only workspace roots**
    (`kiln/crates/kiln-plugin/src/fs.rs:5-8`), and the tools directory is
    normally outside them. When an open root overlaps it (an ancestor such as
    the home directory, or a directory inside it), running managed tools are
    stopped and the installed versions purged before the grant takes effect.
    Nothing runs while it lasts, and the directory is purged again when it
    ends. Tools come back only by reinstalling from the signed index (§7.3).
- **A project can't choose a managed tool.** `.tenmoku/settings.toml` can't set
  `project_local`, a tool id or a command for built-ins, as today's narrowing
  has it. The user's `[lsp.servers.<name>] command` still wins over a managed
  tool, because the user's settings come before built-ins.
- **Project tools run only behind the root's write gate** (§4.3).
  - The gate opens at trust.
  - Any `fs.write:workspace` grant closes it, until the user allows project
    tools again. While closed, it contains whatever in-root code a project-local
    program or the mise/direnv layer loads.
  - Inside the gate, project-local programs are recorded at trust and asked
    about when they change.

**Open questions on reopening the write gate.** Review rounds 2 and 3 found the
gate's edges. The lead's decision of 2026-12-10 is that the implementation cards
settle them, with tests, not this record. Each is owned by Mac T2469
(environment capture) or Mac T2470 (environment for runs and DAP). The preferred
answer is the fail-closed direction the owner should take.

- **Q8. Write grants still active after the gate reopens.** Owner: Mac T2470,
  which owns runs, formatters and the servers that load project code. Mac T2469
  owns the project layer's side.
  - **The problem.** If the user reopens the gate while a plugin still holds
    `fs.write:workspace`, the plugin can change dynamically loaded code
    afterwards. That includes:
    - a JS formatter's configuration (`prettier.config.js`, `.prettierrc.cjs`,
      `eslint.config.js` and their plugins), which a formatter on the login
      PATH also runs;
    - TypeScript language-service plugins (`compilerOptions.plugins`), which
      tsserver loads even with its own path pinned outside the root.
  - *Preferred answer:* Allow Project Tools Again is refused while any
    `fs.write:workspace` grant reaching the root is active. It's offered only
    after the grant is revoked or its plugin is uninstalled.
  - Formatter configs that are code, and TypeScript plugins, count as project
    tools: behind a closed gate those formatters don't run, and tsserver is
    started with plugin loading off (`allowLocalPluginLoads: false`, no
    `globalPlugins`).
- **Q9. A granted plugin adding a script that direnv or mise sources.** Owner:
  Mac T2469.
  - **The problem.** A plugin with a write grant can add or change a file that
    an unchanged `.envrc` or `mise.toml` sources or templates. The next
    project-layer run would execute it.
  - *Preferred answer:* the layer runs only while no write grant reaching the
    root is active (Q8's rule). Reopening is treated as **re-trusting**: the
    prompt says files may have changed while <plugin> had access, and defaults
    to Keep Closed. The user consents to the tree as it stands at reopening,
    as at first trust.
- **Q10. Resolutions in flight when a grant arrives or the gate closes.** Owners:
  Mac T2469 for the project layer, Mac T2470 for runs and adapters.
  - **The problem.** A mise or direnv run, or a project-local launch, may be
    running when a grant arrives. A plugin could write a sourced file mid-run,
    or a stale result could be published after the gate closes.
  - *Preferred answer:* a grant takes effect only after every gate it reaches
    has closed. Closing is one step under the gate state's lock:
    1. bump the root's generation (§3.2);
    2. kill in-flight project-layer process groups;
    3. reject any result from an older generation;
    4. stop project-local servers.

    Only then is the plugin's preopen made writable. User-started runs and
    debug sessions keep running, but nothing new starts from project tools.

**Open questions on the tools-directory overlap.** Review round 3 of rev 2 found
edges in §7.3's overlap rule (ES-36). Per the lead's decision of 2026-12-10
(round 3), the implementation cards settle them, with tests, not this record.
Each is owned by Mac T2470, which owns the tools-directory overlap and its lock.
None involves environment capture, so none is Mac T2469's. The preferred answer
is the fail-closed direction the owner should take.

- **Q11. A forged install that a crash leaves behind.** Owner: Mac T2470.
  - **The problem.** While an overlap lasts, a plugin can forge an installed
    tree and `installed.toml`. If the app crashes before the end-of-overlap
    purge and restarts without that root open, the startup check finds no
    overlap, and the forged install could be launched.
  - *Preferred answer:* `tools.json` carries a SHA-256 for every file of each
    target, under the index signature. Before the first launch of each version
    in every app session, every file is checked against it, and any mismatch
    or extra executable marks the version broken. Nothing on disk is trusted.
- **Q12. Installs in flight when a grant arrives.** Owner: Mac T2470.
  - **The problem.** An install already downloading or unpacking, perhaps
    already verified, can have its staging tree changed by the plugin. It
    could then rename that tree into place after the grant.
  - *Preferred answer:* the grant path cancels and joins every in-flight
    install, and discards its staging, before the preopen turns writable. An
    install's commit re-checks the overlap under the lock and aborts if one
    exists.
- **Q13. A plugin replacing the tools lock file.** Owner: Mac T2470.
  - **The problem.** A plugin can unlink or rename `<state>/tools/.lock` and
    create another. Processes holding the old inode and processes opening the
    new one then take different locks, so launch, purge and install no longer
    serialize.
  - *Preferred answer:* coordinate through a lock outside every workspace: a
    Linux abstract socket, or a named kernel object on macOS and Windows. Any
    file lock still used is checked by inode after it's taken, and a mismatch
    fails closed.

**Other trust rules.**

- **Remote windows** get no Install, Set up or project-local lookup until the
  remote host runs programs. Then installs go to the **remote host's** state
  directory, done by tenmoku-server on the user's click in the local window.
  That's open question **Q5**.

**Decision.** Downloads happen only on a click, offered only for trusted local
roots. Managed tools are Tenmoku's own, run under built-in specs outside
extension and project consent, and protected by the index signature, the install
hash and the ownership check. Project-local programs follow T2314's record, and
project tools run only behind the root's write gate. Reopening the gate and
in-flight runs are open questions Q8 to Q10, owned by Mac T2469 and Mac T2470.
The tools-directory overlap's edges are Q11 to Q13, owned by Mac T2470. Each has
the fail-closed preferred answer above.

## 10. Install UI

Each text hint gets an **Install** button when a tool entry's `provides` names
the missing thing for this platform. Otherwise the text stays as it is, as with
lldb-dap.

| Where | Today | Becomes |
|---|---|---|
| A primary server's status ("pyrefly not found…; install it with pip install pyrefly", `server.rs:865-880`) | text in the status item's tooltip and the log | the status item's menu gets "Install pyrefly (12 MB)". The first time it's missing in a session, a toast makes the same offer |
| A missing add-on (`lsp.rs:2283-2300`, once per session) | toast naming the npm package | the same toast with Install and Not now choices |
| A debug adapter not found (`debug_session/launch.rs:204-212`, `debug.ftl:51-55`) | error toast with the hint | the toast gets Install. After the install, the launch continues on its own (the session's options are resolved again) |
| An external or pack formatter's program missing (`FormatError::NotFound`) | quiet fallback | unchanged; Set up (§12) covers it |

**Reuse, not new widgets (AGENTS.md).**

- **The offer toast.** It's the grammar prompt's: `Toast::info(..).choices(..)`
  pushed on `ToastLayer`, `Owner::tell` for errors, and session-only Not now
  (`grammar_prompt.rs:670-741`, `:900-916`). That toast-and-answers part is
  factored into `install_offer.rs`, which the grammar prompt, the Install
  buttons and Set up all use (ES-12).
- **Progress.** It's an operation in the status bar's list
  (`crates/fe-workbench/src/operations.rs:1-12`, `Operation::fraction`): "Installing
  TypeScript language server, 4.1 of 9 MB". Updates are throttled to 10 a
  second. The "Installing…" toast is the grammar prompt's (`grammar_prompt.rs:745-772`).
- **Failure.** It's `Toast::error` with why and a **Retry** choice, which runs
  the whole install again:
  - "The download didn't match the signed index, so nothing was installed."
  - "Couldn't reach github.com: …"
  - "Not enough space in <dir>."
  - "<dir> is writable by other users, so nothing was run from it."
- **Success.** A short info toast. The server, adapter or formatter that wanted
  the tool starts at once.
- **Accessibility.** Each choice has an accessible name with the tool and size.
  Install start, finish and failure are announced, as toasts are
  (`crates/fe-workbench/src/toast.rs:1311`). Every control can be reached and
  activated from the keyboard, through the toast's existing focus handling.
- **Strings.** They go through a new `crates/fe-workbench/l10n/en-US/tools.ftl`
  catalogue. Sizes are formatted as the grammar prompt formats them.

**Decision.** Each hint with a matching tool gets an Install button. The offer
toast is the grammar prompt's, factored into `install_offer.rs`. Progress shows
in the operations list, failures get a Retry toast, and every string goes through
`tools.ftl`.

## 11. Wasm packs: ruff and biome

**Why they're built by us.** Upstream ships only wasm-bindgen builds for
`wasm32-unknown-unknown`:

- ruff: `ruff_wasm` (0.17.x) on crates.io, and npm `@astral-sh/ruff-wasm-*`.
- biome: `biome_wasm`, which is `publish = false`, and npm `@biomejs/wasm-*`.

Those need a JavaScript host. A `wasm32-wasip2` component for our plugin host is
ours to build.

**Where they're built.** Each pack is a guest crate in
`extensions/plugins/<name>/`, like `extensions/plugins/todos` (`fd3d61f70`): its
own `Cargo.toml`, `Cargo.lock`, `build.zsh`, `extension.toml` and `LICENSE`.
Unlike the small first-party plugins, its `.wasm` **isn't checked in**, because
of its size. The registry workflow builds it with `--locked` in the `build` job,
which already installs `wasm32-wasip2` (`.github/workflows/grammars.yml:82-83`).

### 11.1 Crates and pins

- **ruff.** A git pin, `{ git = "https://github.com/astral-sh/ruff", tag = "0.17.5" }`.
  That's the version the Python-servers check used (`v5wbbnbz17-python-servers.md:110`).
  - **Crates:** `ruff_python_formatter`, `ruff_linter`, `ruff_workspace`,
    `ruff_python_parser`, `ruff_source_file`, `ruff_text_size`.
  - The guest follows what `crates/ruff_wasm/src/lib.rs` does with them, minus
    wasm-bindgen.
  - **Why git and not crates.io.** Only `ruff_wasm` is on crates.io, and it
    brings wasm-bindgen.
- **biome.** A git pin, `{ git = "https://github.com/biomejs/biome", rev = "2bd04a2562b4930613dfdf6e394454fb67619f7a" }`:
  the `@biomejs/biome@2.6.10` release tag, checked on 2026-12-10 with
  `git ls-remote`. It's a lightweight tag, so that's the commit itself. Its
  `packages/@biomejs/biome/package.json` says 2.6.10, `MIT OR Apache-2.0`, and
  every crate below exists at that commit. A `rev` is used rather than the tag,
  because a tag can move.
  - **Crates:** `biome_service` (workspace, settings and config loading),
    `biome_fs`, `biome_js_formatter`, `biome_json_formatter`,
    `biome_css_formatter`, `biome_analyze` and the language analyzers.
  - The guest follows `crates/biome_wasm` minus wasm-bindgen.

### 11.2 Config, capabilities and limits

- **Config discovery.** It goes through the **`fs.read:workspace`** capability.
  The plugin host preopens trusted roots
  (`crates/fe-workbench/src/plugin_host.rs:1361-1369`), so ordinary `std::fs`
  under wasip2 reads files there:
  - `ruff_workspace`'s resolver finds `pyproject.toml`, `ruff.toml` and
    `.ruff.toml` up from the file;
  - biome's loader finds `biome.json` and `biome.jsonc`.

  Untrusted roots have no preopen, so the pack runs with defaults. That's the
  same as an untrusted root's other tools, which don't run at all.
- **Capabilities** are fixed in the tool entry and shown at install: `commands`,
  `buffer.read`, `buffer.write`, `decorations` and `fs.read:workspace`. There's
  no `process.spawn` and no `net`.
- **Size.** The archives are expected well under the 64 MiB cap. ruff-wasm's npm
  build is about 12 MB of wasm, and biome's about 25 to 30 MB, both smaller
  compressed. The first card of each pack measures the real component and
  records it. A pack over the cap is open question **Q6**.
- **Load latency.** The ruff spike card hasn't landed, so there are no
  measurements for these packs yet. The plugin record's numbers
  (`docs/decisions/dqsjfernkt-plugins-stage-3.md:1121-1136`) are:
  - Cranelift compiles 2 to 3 MB of wasm a second: 997 ms for 2.8 MB;
  - a cached load is 35 to 40 times faster.

  So a 12 to 30 MB component costs **about 4 to 15 s to compile cold** and about
  0.3 to 0.8 s from the cache. That decides three things:
  - **Never at startup.** Today plugins load eagerly when the extension set is
    applied (`plugin_host.rs:288-308`). Packs get **lazy activation**:
    `activation = ["language:python"]` in `extension.toml`. They compile on the
    background executor when the first buffer in that language opens (ES-17).
  - **Compiled right after install**, in the background, so the first use hits
    the compile cache (`kiln/crates/kiln-plugin/src/cache.rs`).
  - **While compiling**, a format request falls through to the next source in
    the precedence below, and lint results simply arrive later. Windows never
    trusts the compile cache (`dqsjfernkt-plugins-stage-3.md:127`), so it pays
    the cold compile on first use in every launch. That's open question **Q3**.
- **Format and lint latency.**
  - **Formatting** runs under the interactive tier, whose 100 ms call deadline
    and 64 MiB memory cap (`kiln/crates/kiln-plugin/src/limits.rs:20`, `:29`)
    are too tight for a 30 MB component. First-party packs get
    `call_deadline_ms = 1000` and `memory = 256 MiB` by default in
    `[extensions.plugin_limits."tenmoku.ruff"]` and `."tenmoku.biome"`. That's
    within the stage-3 ranges (`dqsjfernkt-plugins-stage-3.md:244-256`), and the
    user can override it.
  - **Linting** runs as a background job (10 min wall, 256 MiB,
    `limits.rs:60-70`). It's debounced 300 ms after the last edit.
  - The pack's own card records p50 and p99 format time for a 1,000-line and a
    10,000-line file.
- **Packs run without the plugins preview.** The plugin host is gated by
  `extensions.plugins_preview` (`plugin_host.rs:1-9`). A tools-index pack runs
  whether or not the preview is on: it's first-party, signed, and has fixed
  capabilities.

### 11.3 Formatter precedence

Today the order is the external formatter or the language server, by
`formatters.<language>.prefer`, and the plugin formatter only when neither
formatted (`crates/fe-workbench/src/lsp_format.rs:132-226`,
`crates/fe-workbench/src/plugin_format.rs:4-9`). With packs:

1. `[formatters.<language>]` from the user's settings, as today.
2. **A project-local formatter the project configured** (§12), in this order:
   - `node_modules/.bin/prettier`, with a prettier config;
   - `node_modules/.bin/biome`, with `biome.json(c)`.

   The project's pinned version beats our pack.
3. **A managed tool or pack whose config the project has**, in this order:
   - the managed prettier (ES-18), with a prettier config and no project-local
     prettier;
   - the biome pack, with `biome.json(c)`;
   - the ruff pack, with `ruff.toml`, `.ruff.toml` or `[tool.ruff]` in
     `pyproject.toml`.

   A JS/TS root with both a prettier config and `biome.json` formats with
   prettier, as step 2 does.
4. The language server.
5. A pack with no project config, as the plugin formatter is today: last.

A step's candidates are tried in the order listed. A candidate is eligible when
its condition holds (its config is there, and for step 2 the project's copy), and
it's resolved by id (§4.4): a pack loads in the plugin host, and the managed
prettier runs on Node. An eligible candidate that's unavailable (its runtime
missing or too old, its program outside `<install>`, a pack still compiling) is
skipped for the **next candidate in the same step**. Only when no candidate in a
step is eligible and available is the next step tried. So a JS root with a
prettier config and `biome.json`, the biome pack installed and no usable Node,
formats with the biome pack, not the language server.

A TypeScript project with `biome.json` formats with biome, not tsserver. One
with neither file formats as it does today.

This precedence picks **formatters only**. Which linters run is §11.5's rule.

### 11.4 Lint results, licences and notices

- **Lint results** go through the plugin diagnostics API: `diagnostics.publish`,
  at most 10,000 per buffer (`crates/fe-plugin/wit/diagnostics.wit:29-41`). They
  show as a server's do (`crates/fe-workbench/src/plugin_diagnostics.rs:1-12`).
  When the native `ruff server` add-on runs for the root, the ruff pack
  publishes nothing, so there are no duplicate diagnostics.
- **Licences.** ruff is MIT. biome is MIT OR Apache-2.0.
  - Each pack archive carries `LICENSE` and a `THIRD_PARTY.md`, generated at
    build from its `Cargo.lock`, listing every crate compiled in and its
    licence.
  - The repo's `THIRD_PARTY.md` gets one row per pack source directory.
  - The tool entry's `notice` points at the archive's `THIRD_PARTY.md`, which
    the installed-tools list opens.

### 11.5 Linters

Linters aren't chosen by §11.3, which picks one formatter. Each linter below runs
on its own when its condition holds, whatever formats the file, so several can
lint one file:

| Linter | Languages | Runs when | Silent while |
|---|---|---|---|
| the eslint server (ES-31) | JavaScript, JSX, TypeScript, TSX | the root has `eslint.config.*` or `.eslintrc*`, and its gate is open (§4.3) | never |
| the biome pack | JavaScript, JSX, TypeScript, TSX, JSON, CSS | the root has `biome.json(c)` | on JavaScript, JSX, TypeScript and TSX files only: the eslint server runs for the root, unless `biome.json(c)` sets `linter.enabled` to `true` explicitly (biome's own default is on). JSON and CSS always keep biome's lint |
| the ruff pack | python | installed (ruff's default rules without a config) | the native `ruff server` add-on runs for the root (§11.4) |

- **Sources.** Each linter publishes under its own source (`eslint`, `biome`,
  `ruff`), as a server does. Diagnostics from different linters, or from a
  linter and the language server, are never merged or deduplicated. Duplicates
  are avoided only by the last column, which covers the pairs whose rules
  overlap.
- **Following the running server.** "Runs" means running for that root now.
  The biome pack is silenced only for the languages the eslint server covers,
  so in a root with both configs, JSON and CSS files keep biome's diagnostics.
  When the eslint server or the ruff server starts, the pack's diagnostics for
  that root, in those languages, are cleared. When it stops, or never starts
  (gate closed, Node missing), the pack lints them again.
- **A pack lint in flight when a server starts or stops** is open question
  **Q14**, owned by ES-23. Preferred fail-closed answer: each lint run carries
  the generation of the latest server-start clear for its root, and a result
  from an older generation is dropped, never published.
- **Unavailable.** A linter that can't run (a pack still compiling, the eslint
  server's Node missing) publishes nothing, and its status says why. Nothing
  else stands in for it, and it never changes which formatter §11.3 picks.
- **Versions.** A managed linter is resolved by its id (§4.4). The biome pack
  lints with its pinned version, even when the project has its own
  `node_modules/.bin/biome` for formatting. A `biome.json(c)` that version can't
  load is reported once in the status, with no diagnostics. A project's own ruff
  is the ruff server's (§4.1), which silences the pack.

**Decision.** ruff and biome become wasip2 guest crates built by our registry
workflow from git-pinned upstream crates. Config is read through
`fs.read:workspace`. Packs activate lazily, are compiled after install, get raised
first-party limits, and run without the preview. A project-configured pack
formats ahead of the language server, and a project-local formatter ahead of the
pack. Within a precedence step, each eligible candidate is tried in turn before
the next step. Linters aren't chosen by that precedence: each runs when its config
is there, under its own source, and the biome and ruff packs go silent, for the
languages that server covers, while the eslint or ruff server runs. A pack lint
in flight across a server's start is Q14, owned by ES-23.

## 12. Ecosystem packs and first open

**The pack format.** The packs are compiled-in data,
`extensions/ecosystems/ecosystems.toml`, read with `include_str!`. They're not in
the index, because they decide what the app offers and reference tools by id.
Per ecosystem:

```toml
[ecosystem.python]
name = "Python"
markers = ["pyproject.toml", "setup.py", "requirements.txt", "uv.lock", "Pipfile"]
servers = ["pyrefly", "ruff"]                 # spec names, in the order a Set up offers them
adapters = ["debugpy"]
packs = ["ruff"]                              # tool ids of wasm packs
format_config = ["ruff.toml", ".ruff.toml", "pyproject.toml#tool.ruff", "pyproject.toml#tool.black"]
toolchain_installs = []                       # commands run in a task tab on Set up, see below
```

| Ecosystem | Markers | Server | Formatter (format-on-save default when present) | Linter | Debugger | What Set up installs |
|---|---|---|---|---|---|---|
| Rust | `Cargo.toml`, `Cargo.lock` | rust-analyzer | rustfmt through rust-analyzer. **On** with `rustfmt.toml` or `.rustfmt.toml` | rust-analyzer's check | lldb-dap, else codelldb | `rustup component add rust-analyzer` in a task tab, when rustup is found (otherwise, if Q7 is accepted, the rust-analyzer release binary as a native tool); codelldb when lldb-dap isn't found |
| Python | `pyproject.toml`, `setup.py`, `requirements.txt`, `uv.lock`, `Pipfile` | pyrefly | ruff pack. **On** with `ruff.toml`, `.ruff.toml`, `[tool.ruff]` or `[tool.black]` | ruff pack, silent while the ruff server runs (§11.5) | debugpy | pyrefly (its native binary from the PyPI wheel), the ruff pack, debugpy (the upstream `none-any` wheel, run with `PYTHONPATH`) |
| JS/TS | `package.json`, `tsconfig.json`, `jsconfig.json` | typescript-language-server | project prettier, else project biome, else the biome pack. **On** with `.prettierrc*`, `prettier.config.*`, a `"prettier"` key in `package.json`, or `biome.json(c)` | the eslint server, with `eslint.config.*` or `.eslintrc*`; the biome pack with `biome.json(c)`, silent on JS/TS files while the eslint server runs unless its linter is turned on, and always on for JSON and CSS (§11.5) | js-debug | typescript-language-server bundle (and Node, §6), eslint server bundle when configured, biome pack when configured, managed prettier only when a prettier config exists and `node_modules` has none, js-debug |
| Go | `go.mod`, `go.work` | gopls | gofmt through gopls. **On** whenever `go.mod` is present, because gofmt has no config and is universal in Go | gopls | delve | `go install golang.org/x/tools/gopls@latest` and `go install github.com/go-delve/delve/cmd/dlv@latest` in a task tab, when `go` is found |
| Java | `pom.xml`, `build.gradle(.kts)`, `settings.gradle(.kts)` | jdtls | jdtls. Default stays off: there's no standard config | jdtls | java-debug through jdtls (`builtin.rs:86-93`) | jdtls, upstream tarball (EPL-2.0, `k8wtx096gg-lemminx-server.md:28-32` decides its notice), run on the environment's Java 21 (§6). With no Java 21, the offer links the JDK installer instead |
| C# | `*.sln`, `*.slnx`, `*.csproj` | csharp-ls | csharp-ls. Default stays off | csharp-ls | netcoredbg (the debugger record's D22) | `dotnet tool install --global csharp-ls` in a task tab, when `dotnet` is found; netcoredbg, upstream release per OS, once D22's adapter spec exists |

**Toolchain-run installs.** These are rustup, `go install` and `dotnet tool`. They
run the user's own toolchain, visibly, in a task tab through the task runner
(`crates/fe-workbench/src/task_run.rs`, `07bdc45fe`). They run only on the Set up
or Install click, and only in a trusted root. That's because the toolchain
version matters (gopls built by the user's Go). When it ends, the servers waiting
on that command resolve again.

**Detection off the main thread.**

- Detection uses `fe_project::folder_markers` (`crates/fe-project/src/folder_markers.rs:43-62`,
  `MarkerProbe::run` `:187`), run by `cx.background_spawn`, as the project
  panel does (`project_panel.rs:1771-1773`). The marker list gains `tsconfig.json`,
  `jsconfig.json`, `go.work`, `setup.py`, `requirements.txt`, `uv.lock` and
  `Pipfile`.
- Detection starts when the root's trust resolves to trusted.
- **"What's missing"** is resolved against the root's snapshot, on a background
  thread, **only once the root's resolution is `Final`** (§3.4): the base
  capture and every applicable project layer have succeeded, failed or timed
  out. Offering an install from a provisional environment would offer tools the
  user already has.

**One Set up toast** per root per session, after detection, at most one at a
time across windows. It reuses `install_offer.rs` (§10), factored from
`grammar_prompt.rs`:

- The text: "This is a Python project. Set up pyrefly, Ruff and debugpy
  (31 MB)?" It lists only what's missing.
- **Set up** installs them in sequence, each starting what needs it as it lands,
  as grammar pack installs do (`mmjrn0hj4f-grammar-prompt-packs.md:90-102`).
- **Not now** lasts for the session. Closing the toast counts as Not now, as in
  `grammar_prompt.rs:16-17`.
- **Don't ask for Python projects** is persisted in `<state>/setup_prompt.json`
  as `never_ecosystems`. It's written on the background executor, as
  `grammar_prompt.json` is (`grammar_prompt.rs:65`, `:686-699`).
- **A root that's several ecosystems** (Rust and JS) gets one toast naming both.
- The grammar prompt is never shown in the same moment for the same root. Set up
  includes any missing grammar for the ecosystem's languages.

**The format-on-save default.**

- **What counts.** When the root has a file in its ecosystem's `format_config`,
  `editor.format_on_save` defaults to **true** for files under that root. For
  `pyproject.toml#tool.ruff`, it counts only when that table exists.
- **A default, never an override.** It's a per-root default layer below every
  settings layer. Any explicit `format_on_save` wins, whether `false` or `true`,
  user or project. It's applied through the workbench's settings reload
  (`crates/fe-workbench/src/workbench_root.rs:578-579`).
- **It's shown.** The status item's format tooltip says "Format on save: on
  (from biome.json)".

**Decision.** Ecosystem packs are compiled-in data naming markers, servers,
adapters, packs and formatter configs, as in the table. Detection runs in the
background after trust, and "missing" is judged only on a fresh environment. One
Set up toast per root, through `install_offer.rs`, has Not now and a persisted
per-ecosystem Don't ask. Format on save defaults on from formatter config files,
below every explicit setting.

## 13. Startup budget

| Part | What runs | When | Thread | Waits for it |
|---|---|---|---|---|
| Base environment (env cards) | read the saved capture | at launch | background executor (file read) | nothing: consumers start from it, or from Tenmoku's environment if none |
| | fresh capture: login shell, interactive | after the first frame is presented, so the shell doesn't compete with it for CPU | a thread of its own, 10 s timeout | nothing. On arrival, ES-3 restarts what's affected |
| Project environment | read the saved project layer | when the root's trust resolves | background executor | nothing |
| | `mise env --json`, then `direnv export json` on its result | after trust, on an input file change, on a new base generation; a newer generation cancels an older run | a background thread per root, 10 s timeout per step | nothing. Only the current generation is published; ES-3 restarts what's affected |
| Project-local lookup | read the root's gate state, stat `node_modules/.bin/<x>` etc., hash the entry script | at each launch of a server or formatter | that server's thread, or the formatter's run thread | that launch only |
| Consent record of project-local programs, and the gate | hash each entry script; read the plugin grants | at trust, and on each `fs.write` grant | background (`lsp_project_consent.rs:234` is already off the main thread) | the program, not the window |
| Tools index | fetch `tools.json` and `.sig` | the cached copy at launch; a refresh after 24 h | background executor, as `grammar_registry.rs:673-702` | nothing |
| Ecosystem detection | marker probe, then "what's missing" | after trust, then once the root is `Final` (§3.4) | background executor | nothing. The toast appears when it's ready |
| Install | download, hash, unpack, rename | only after a click | background executor; unpacking on a thread of its own | nothing. The main thread gets throttled progress events |
| Node probe | `node --version` | the first time a Node tool launches; cached | the launching thread | that launch |
| Wasm pack | compile and load | on the first buffer of its language, and right after install; **never at launch** | background executor, then the plugin's own thread | format and lint for that language, which fall through or arrive late |
| Tools GC | remove unused versions | 30 s after launch, after each install | a background thread | nothing |

**What the main thread does.** It only receives results:

- snapshots;
- statuses;
- progress;
- the toast.

It **never** calls anything that can run the login shell, mise, direnv, a
download or an unpack.

**Checks.**

- **The perf budgets don't move.** `tenmoku --perf` keeps its budgets for
  `startup.warm` and `startup.cold` (`crates/fastedit/src/perf_budgets.rs:43-54`,
  `perf-budgets.toml`) unchanged.
- **ES-22**, run with `--perf`, checks that a fake `$SHELL` that sleeps 30 s, a
  fake `mise` that sleeps 30 s and a pending install don't move
  `file_shown_ms`.
- **A main-thread guard.** `fe_host::main_thread::mark()` is set by the app on
  the main thread. `LoginPath`, the environment capture, the project layer and
  the tool installer each `debug_assert!` they aren't on it, so a test or debug
  build panics on a regression.
- **A visible milestone.** `--perf` prints "environment captured" and "project
  environment" as milestones. They're shown for information and have no budget,
  since nothing waits for them.

**Decision.** Every part runs after launch on a background thread or executor.
The main thread only receives results. Waiting is per consumer: a server waits
only for its own launch, and a format request falls through. The `--perf`
budgets stay where they are, and ES-22 plus a debug-build main-thread guard check
it.

## 14. Card breakdown

Every card is size s or m, and each lands alone. Each card's scope is taken from
the named landed precedent's `git show --stat`. The `l10n`, `lib.rs` and
`tests/mod.rs` lines follow the precedent. "Linux-OK" means a Linux lane can do
and check all of it. "Mac-only" means it needs the Mac. Every card's criteria
include the startup rule (§1): what it adds runs off the main thread and nothing
at startup waits for it.

### Existing cards

- **The two env cards** (background whole-environment capture, and starting from
  the saved capture) are **kept as filed**. This record extends them: ES-3 is
  the restart card, and ES-1 and ES-2 add the project layer on their interface.
  If the env cards haven't removed the debug session's second `LoginPath`
  (`debug_session/launch.rs:36-55`), ES-2 does.
- **T1860** (D14, the adapter install flow, inbox, size l) is **superseded**:
  - Its pins move from the app to the signed index.
  - Its `tenmoku.debug_<name>` extension installs become the tools directory.
  - Its toast becomes `install_offer.rs`.
  - Its work is split across ES-6, ES-7, ES-9, ES-14 and ES-16, all s or m.
  - Its criteria (a wrong hash writes nothing; the installed adapter resolves;
    nothing downloads without the click) are carried by ES-7 and ES-14.
- **T1867** (D23b js-debug, inbox) is **rescoped** to ES-15: the js-debug spec
  plus its tool entry, on the managed Node. Multi-session has landed
  (`crates/fe-dap/src/session/actor.rs:1181-1182`), so it no longer waits for it.
  The install comes from ES-7 and ES-14 instead of D14.
- **T2314** (record at trust for in-root environments; blocked, lent to argon) is
  **kept** as it is. ES-5 depends on it and extends its record to project-local
  programs.

### Phase 1: environment

**ES-1. Project environment from mise and direnv in trusted roots.** Size m.
Linux-OK.
- **Precedent:** `7d778e529`, a per-root environment found before a launch.
- **Scope:** `crates/fe-lsp/src/project_env.rs` (new), `crates/fe-lsp/src/launcher.rs`,
  `crates/fe-lsp/src/lib.rs`, `crates/fe-lsp/l10n/en-US/fe-lsp.ftl`,
  `crates/fe-workbench/src/lsp.rs`, `crates/fe-workbench/l10n/en-US/lsp.ftl`.
- **Behaviour:** §3.1 and §3.2. mise runs first; direnv runs on base + mise.
  The failure table holds. The result is cached and saved, and the watcher
  includes the decoded `DIRENV_WATCHES` files.
- **Depends on:** the env cards, ES-29 (the layer runs only behind an open
  gate).
- **New tests:** `crates/fe-lsp/src/project_env_tests.rs` and
  `crates/fe-workbench/src/lsp_project_env_tests.rs`. They use fake `mise` and
  `direnv` scripts covering:
  - independent mise and direnv `PATH` additions, both kept;
  - an `.envrc` that does `use mise`;
  - each row of the failure table;
  - a blocked `.envrc`, a timeout and an untrusted root;
  - the cache key;
  - a change to a `DIRENV_WATCHES` file rerunning the layer.

**ES-28. Project environment generations and the `Final` state.** Size m.
Linux-OK.
- **Precedent:** `c5eecf560`, cancelling launches in progress.
- **Scope:** `crates/fe-lsp/src/project_env.rs`, `crates/fe-lsp/src/manager.rs`,
  `crates/fe-lsp/src/launcher.rs`, `crates/fe-lsp/src/lib.rs`,
  `crates/fe-workbench/src/lsp.rs`, `crates/fe-workbench/src/tests/mod.rs`.
- **Behaviour:**
  - Each root's resolution has a generation (§3.2). A newer one cancels the
    older run's process group, and only the current generation is published.
  - Untrusting cancels and discards.
  - The base layer's `Failed` terminal state, with its inbox entry.
  - The per-root `Provisional` and `Final` states, with not-found and install
    offers held until `Final` (§3.4).
- **Depends on:** ES-1.
- **New tests:** `crates/fe-workbench/src/tests/project_env_generations.rs`:
  - two runs completing out of order, where the older result is dropped and
    restarts nothing;
  - untrust during a run;
  - a server mise supplies, never reported missing while mise is slow;
  - a failed or timed-out base capture making the root `Final` and reporting
    the not-found then.

**ES-2. The root's environment reaches runs, tasks, formatters, adapters, kernels
and agents.** Size m. Linux-OK.
- **Precedent:** `3236045ff`.
- **Scope:** `crates/fe-workbench/src/run_process.rs`, `crates/fe-workbench/src/task_run.rs`,
  `crates/fe-workbench/src/external_format.rs`, `crates/fe-workbench/src/debug_session.rs`,
  `crates/fe-workbench/src/debug_session/launch.rs`, `crates/fe-workbench/src/notebook_kernel.rs`,
  `crates/fe-workbench/src/agent_command.rs`, `crates/fe-workbench/src/tests/mod.rs`.
- **Depends on:** ES-1.
- **New tests:** `crates/fe-workbench/src/tests/project_env_consumers.rs`.

**ES-3. Restart what a fresh environment changes (the restart card).** Size m.
Linux-OK.
- **Precedent:** `ae06644a4`, restart for every configured server.
- **Scope:** `crates/fe-lsp/src/manager.rs`, `crates/fe-workbench/src/lsp.rs`,
  `crates/fe-workbench/l10n/en-US/lsp.ftl`, `crates/fe-workbench/src/tests/mod.rs`.
- **Behaviour:** §3.4's rule.
  - Each launch records its effective environment. A newer snapshot is compared
    with it, outside the volatile set, and on the resolved command's identity.
  - Language servers restart once, quietly, keeping documents.
  - Adapters in a session, runs, tasks and kernels use the new environment next
    time.
- **Depends on:** the env cards.
- **New tests:** `crates/fe-workbench/src/tests/lsp_env_restart.rs`. Pairs of
  snapshots that differ:
  - in `PATH`;
  - in an arbitrary inherited variable (`SSL_CERT_FILE`);
  - by a removed variable;
  - only in volatile ones, which must not restart.

### Phase 2: project-local tools

**ES-4. Project-local lookup: `node_modules/.bin`, `vendor/bin`, `bundle exec`.**
Size m. Linux-OK.
- **Precedent:** `7d778e529`, environment bin first.
- **Scope:** `crates/fe-lsp/src/launcher.rs`, `crates/fe-lsp/src/registry.rs`,
  `crates/fe-lsp/src/lib.rs`, `crates/fe-lsp/src/project_local.rs` (new),
  `crates/fe-config/src/settings.rs`, `crates/fe-config/settings.schema.json`,
  `crates/fe-workbench/src/external_format.rs`.
- **Behaviour:** off unless the host enables it for a root; ES-5 enables it.
- **Depends on:** none.
- **New tests:** `crates/fe-lsp/src/tests/launcher/project_local.rs`. Nearest
  `node_modules/.bin`, a relative `PATH` entry still skipped, `bundle exec` only
  with the gem in `Gemfile.lock`.

**ES-5. Record project-local programs at trust; ask when they change.** Size m.
Linux-OK.
- **Precedent:** `d8cef88bd`.
- **Scope:** `crates/fe-workbench/src/lsp_project_consent.rs`, `crates/fe-workbench/src/lsp_project_consent/run_files.rs`,
  `crates/fe-workbench/src/lsp_consent.rs`, `crates/fe-workbench/src/lsp_consent_prompt.rs`,
  `crates/fe-workbench/src/lsp.rs`, `crates/fe-workbench/l10n/en-US/extensions.ftl`,
  `crates/fe-workbench/src/tests/mod.rs`.
- **Behaviour:** §4.3's record, for `node_modules/.bin`, `vendor/bin` and
  `bundle exec`. Each program is recorded at trust (path, target, entry hash)
  and asked about when it changes, one prompt per root. Every answer state
  (pending, declined, allowed) is terminal, as in §4.3's table. It enables
  ES-4's lookup only behind an open gate.
- **Depends on:** ES-4, ES-29, T2314.
- **New tests:** `crates/fe-workbench/src/tests/project_local_consent.rs`:
  - one prompt for several changed programs;
  - the next source used while pending;
  - a pending program with no other source reporting "waiting for your
    answer", not "not found", and not counted missing by Set up;
  - a declined program not asked again until it changes, and reported not
    found when there's no other source;
  - an ancestor-trusted root asking.

**ES-29. The project-tools write gate.** Size m. Linux-OK.
- **Precedent:** `d8cef88bd`, which asked before running a project server
  command after trust and warned at grant time that `fs.write` reaches files
  the editor runs.
- **Scope:** `crates/fe-workbench/src/lsp_project_consent.rs`, `crates/fe-workbench/src/lsp_consent.rs`
  (gate state in the consent file), `crates/fe-workbench/src/plugin_host.rs`
  (grant changes close gates), `crates/fe-workbench/src/trust.rs` (Allow Project
  Tools Again in `manage_trust`), `kiln/crates/kiln-plugin/src/warnings.rs`,
  `kiln/crates/kiln-plugin/l10n/en-US/kiln-plugin.ftl`, `crates/fe-workbench/l10n/en-US/extensions.ftl`,
  `crates/fe-workbench/src/tests/mod.rs`.
- **Behaviour:** §4.3's gate.
  - It opens at trust.
  - Any `fs.write:workspace` grant, present or new, closes it for every root
    the grant reaches. It stays closed after a revoke.
  - Allow Project Tools Again reopens it, recorded with the grants it was given
    under.
  - A closed gate makes the project layer `Withheld` (terminal) and skips
    project-local lookup.
  - One inbox entry per root names the plugin.
  - The kiln warning text names no app (the no_gpui boundary check).
  - Reopening and in-flight runs (Q8 to Q10, §9) are left to Mac T2469 and
    Mac T2470. This card builds the gate to their answers if they have
    landed, and otherwise to the preferred fail-closed answers.
- **Depends on:** none. ES-1 and ES-5 consult it.
- **New tests:** `crates/fe-workbench/src/tests/project_tools_write_gate.rs`:
  - a grant closing an open gate, which stops a project-local server and
    withholds the layer;
  - a revoke not reopening it;
  - **a plugin-written new sourced file and a plugin-written module under
    `node_modules` never run**;
  - a closed gate's root being `Final` on the base layer: a missing server
    reported "not found" with its install offer, and Set up offered;
  - reopening running the layer again;
  - a new grant after reopening closing it again.

### Phase 3: tools index, installer and Install buttons

**ES-6. Streamed, hash-checked download to a file in fe-net.** Size s. Linux-OK.
- **Precedent:** `ba796e393`, the fe-net grammar fetch.
- **Scope:** `crates/fe-net/src/download.rs` (new), `crates/fe-net/src/grammar_fetch.rs`,
  `crates/fe-net/src/stream.rs`, `crates/fe-net/src/lib.rs`, `crates/fe-net/Cargo.toml`.
- **Depends on:** none.
- **New tests:** `crates/fe-net/tests/download.rs`. Over-cap `Content-Length`,
  over-cap body, wrong hash leaves no file.

**ES-7. Tools index in fe-registry, fetched and cached by the app.** Size m.
Linux-OK.
- **Precedent:** `620fab47d`.
- **Scope:** `crates/fe-registry/src/tools.rs` (new), `crates/fe-registry/src/lib.rs`,
  `crates/fe-registry/tests/signing.rs`, `crates/fastedit/src/grammar_registry.rs`,
  `crates/fastedit/src/grammar_registry_tests.rs`, `crates/fastedit/src/grammar_install.rs`
  (the host grants).
- **Depends on:** none.
- **New tests:** `crates/fe-registry/tests/tool_index.rs`. Unknown keys dropped,
  unknown kind kept but not installable, malformed entry skipped, serial
  rollback refused, host outside grants unavailable;
  - all four §5.3 examples parsed exactly as written, with omitted lists
    empty and options none;
  - codelldb's windows-x64 `program` override, and jdtls's runtime `args`,
    per-target `args` and `data_seed`;
  - a missing required key, or a native-only key on a wasm-plugin, is
    malformed.

**ES-8. Publish `tools.json` from the registry workflow.** Size m. Linux-OK.
- **Precedent:** `9dfc9329f`.
- **Scope:** `scripts/build-tool-index.sh` (new), `scripts/test-build-tool-index.sh`
  (new), `scripts/publish-grammar-registry.sh`, `.github/workflows/grammars.yml`,
  `docs/release/plugin-registry.md`, `extensions/tools/README.md` (new; one
  `tool.toml` per tool comes with each tool's card).
- **Behaviour:** the build refuses an index in which two entries provide the
  same server or adapter (§4.4), or an entry that's malformed under §5.2.
- **Depends on:** ES-7.
- **New tests:** `scripts/test-build-tool-index.sh`, including both refusals.

**ES-9. The managed tools directory: install, lock, select, in-use and GC.** Size
m. Linux-OK.
- **Precedent:** `015c9a9fa`.
- **Scope:** `crates/fastedit/src/tool_install.rs` (new), `crates/fastedit/src/main.rs`,
  `crates/fastedit/Cargo.toml`, `crates/fe-workbench/src/extension_install.rs`
  (its unpack limits shared rather than copied), `crates/fe-workbench/Cargo.toml`,
  `Cargo.lock`.
- **Behaviour:** the Windows paths are compiled and clippy-checked on Linux.
  - `ToolInstaller::purge` removes every installed version and
    `installed.toml`, under the tools lock, for ES-36's overlap rule (§7.3).
- **Depends on:** ES-6, ES-7.
- **New tests:** `crates/fastedit/src/tool_install_tests.rs`. A wrong hash writes
  nothing; two processes install once; a version in use survives GC; modes
  `0644`/`0755` under umask `077` and `022`; a group-writable root refused; purge removing every version and refusing new
  installs until it's released.

**ES-10. Servers and adapters resolve managed programs and runtimes.** Size m.
Linux-OK.
- **Precedent:** `ddae282ec`, adapter lookup in search dirs, then login PATH.
- **Scope:** `crates/fe-lsp/src/launcher.rs`, `crates/fe-lsp/src/registry.rs`,
  `crates/fe-dap/src/registry.rs`, `crates/fe-dap/src/registry/builtin.rs`,
  `crates/fe-dap/src/launcher.rs`, `crates/fe-dap/src/tests/registry.rs`.
- **Behaviour:** §4.1's order and §4.4's resolution.
  - A built-in server or adapter is resolved by its spec name through the
    selected `ToolEntry` to a whole invocation. It sits between the project
    layer's entries and the rest of the effective `PATH`, and no tools
    directory goes on any `PATH`.
  - A formatter is resolved by tool id after ES-23's precedence chooses it,
    and a linter once §11.5's rule runs it. This card gives the id lookup.
  - A `wasm-plugin` entry is refused by the process launcher; it belongs to the
    plugin host (§4.4).
  - Target: the current `<os>-<arch>`, else `any`; never an emulated one.
  - An unavailable tool (program missing or outside `<install>`, runtime
    missing or too old) reports why and falls through to the `PATH`.
  - The invocation follows §5.2: a target's `program` override, runtime args
    before the program, entry then target args after it, then the spec's, with
    `{install}` and `{data}` substituted.
  - `runtime = "node"` runs `<node> <program>` (§6).
  - Managed tools are skipped while ES-36 withholds them.
- **Depends on:** ES-9, ES-29, ES-36.
- **New tests:** `crates/fe-lsp/src/tests/launcher/managed.rs`:
  - an installed server found by capability although its program is nested in
    the version tree and no `PATH` entry names it;
  - a Node script run as `<node> <install>/<program> <args>`;
  - the codelldb entry: `adapter/codelldb` for linux-x64 and
    `adapter/codelldb.exe` for windows-x64, chosen by an explicit target, so it
    runs on Linux;
  - argument order with runtime args, entry args, target args and spec args all
    present, and `{install}`/`{data}` substituted;
  - a user's `command` setting looked up by `PATH`, not resolved as a managed
    tool;
  - two installed entries providing one server: neither used, and the status
    says so;
  - an entry with only a darwin-arm64 target, on linux-x64: not resolved;
  - Node missing, or older than `min_version`, and a program link pointing
    outside `<install>`: unavailable with the reason, falling through to the
    `PATH`;
  - a `wasm-plugin` entry never started as a process;
  - an effective `PATH` with entries removed, replaced, reordered, prepended
    and appended by the project layer, with the managed tool between the
    prepends and the rest.

  Also `crates/fe-dap/src/tests/registry.rs` gains an adapter resolved through
  a managed codelldb entry.

**ES-11. macOS: clear quarantine on hash-checked files only.** Size s. Mac-only.
- **Precedent:** `ba796e393`.
- **Scope:** `crates/fastedit/src/tool_install.rs`, `crates/fastedit/src/tool_install_tests.rs`.
- **Depends on:** ES-9.
- **New tests:** a `#[cfg(target_os = "macos")]` case in `tool_install_tests.rs`.

**ES-12. Factor the grammar prompt's offer toast into `install_offer.rs`.** Size s.
Linux-OK.
- **Precedent:** `22d89eb24`.
- **Scope:** `crates/fe-workbench/src/install_offer.rs` (new), `crates/fe-workbench/src/grammar_prompt.rs`,
  `crates/fe-workbench/src/lib.rs`.
- **Behaviour:** no change in behaviour. The grammar prompt's tests pass
  unchanged.
- **Depends on:** none.
- **New tests:** `crates/fe-workbench/src/install_offer_tests.rs`.

**ES-13. Install for a missing language server or add-on.** Size m. Linux-OK, plus
a Mac look.
- **Precedent:** `ae06644a4`, the add-on toast.
- **Scope:** `crates/fe-workbench/src/lsp.rs`, `crates/fe-workbench/src/install_offer.rs`,
  `crates/fe-workbench/src/operations.rs`, `crates/fe-workbench/l10n/en-US/tools.ftl`
  (new), `crates/fe-workbench/l10n/en-US/lsp.ftl`, `crates/fe-workbench/src/tests/mod.rs`,
  `crates/fastedit/src/main.rs`.
- **Depends on:** ES-10, ES-12, ES-28 (no offer before the root is `Final`).
- **New tests:** `crates/fe-workbench/src/tests/tool_install_offer.rs`. Nothing
  downloads without the click; progress in operations; Retry after a failure;
  the server starts after install.

**ES-14. Install for a missing debug adapter; codelldb and debugpy entries.** Size
m. Linux-OK.
- **Precedent:** `ddae282ec`.
- **Scope:** `crates/fe-workbench/src/debug_session.rs`, `crates/fe-workbench/src/debug_session/launch.rs`,
  `crates/fe-dap/src/registry/builtin.rs` (debugpy's `PYTHONPATH` from the tool
  dir), `crates/fe-dap/l10n/en-US/debug.ftl`, `extensions/tools/codelldb/tool.toml`,
  `extensions/tools/debugpy/tool.toml`, `THIRD_PARTY.md`.
- **Depends on:** ES-13.
- **New tests:** `crates/fe-workbench/src/tests/debug_adapter_install.rs`.

**ES-15. js-debug: the adapter spec and its tool entry (T1867 rescoped).** Size m.
Linux-OK.
- **Precedent:** `ddae282ec`.
- **Scope:** `crates/fe-dap/src/registry/builtin.rs`, `crates/fe-dap/src/tests/registry.rs`
  (the `pwa-node`/`node` → `None` assertion at `:439-441` flips),
  `crates/fe-dap/l10n/en-US/debug.ftl`, `extensions/tools/js-debug/tool.toml`,
  `THIRD_PARTY.md`.
- **Depends on:** ES-10, ES-16, ES-14.
- **New tests:** `crates/fe-dap/src/tests/registry_js_debug.rs`. A real-adapter
  test follows `docs/decisions/5tx6vd4vty-real-adapter-tests.md`'s pattern.

**ES-16. Node for managed tools: the environment's Node, else a managed Node.**
Size m. Linux-OK.
- **Precedent:** `7d778e529`, finding an interpreter.
- **Scope:** `crates/fastedit/src/tool_install.rs`, `crates/fe-lsp/src/launcher.rs`,
  `crates/fe-dap/src/launcher.rs`, `crates/fe-workbench/l10n/en-US/tools.ftl`,
  `extensions/tools/node/tool.toml`.
- **Depends on:** ES-10.
- **New tests:** `crates/fe-lsp/src/tests/launcher/runtime.rs`. An old user Node
  gets the managed one; a new enough one is used; the managed Node is never on
  `PATH`.

**ES-18. TypeScript language server, eslint server and prettier bundles.** Size m.
Linux-OK.
- **Precedent:** `fd3d61f70`, a first-party package directory with its lockfile
  and build script.
- **Scope:** `extensions/tools/typescript-language-server/{package.json,package-lock.json,build.zsh,tool.toml,NOTICE.md}`,
  the same four files for `eslint-server` and `prettier`, `THIRD_PARTY.md`.
- **Depends on:** ES-8, ES-16.
- **New tests:** `scripts/test-build-tool-index.sh` cases for the bundles; a
  `real_server_` case in `crates/fe-lsp/tests/real_server.rs`, in the slow
  group.

**ES-19. Installed tools in Extensions: Show Installed, with Update and
Uninstall.** Size m. Linux-OK.
- **Precedent:** `268141919`.
- **Scope:** `crates/fe-workbench/src/extensions_picker.rs`, `crates/fe-workbench/src/tool_manage.rs`
  (new), `crates/fe-workbench/src/lib.rs`, `crates/fe-workbench/src/workbench_commands.rs`,
  `crates/fe-workbench/src/command_catalog_tests.rs`, `crates/fe-workbench/src/typed_command_ids_tests.rs`,
  `crates/fe-workbench/l10n/en-US/tools.ftl`.
- **Depends on:** ES-9, ES-13.
- **New tests:** `crates/fe-workbench/src/tool_manage_tests.rs`. Uninstall stops
  dependents, and the inbox entry offers updates.

**ES-30. pyrefly as a managed tool.** Size s. Linux-OK.
- **Precedent:** `ddae282ec`, a built-in found by lookup.
- **Scope:** `extensions/tools/pyrefly/tool.toml`, `crates/fe-lsp/src/registry.rs`
  (the spec's `install` hint only for platforms with no target),
  `scripts/test-build-tool-index.sh`, `THIRD_PARTY.md`.
- **Behaviour:** fetched from upstream, the PyPI platform wheels
  (`files.pythonhosted.org`), keeping `pyrefly-*.data/scripts/pyrefly`. The
  project's `.venv` copy still comes first (§4.1).
- **Depends on:** ES-8, ES-10.
- **New tests:** a case in `crates/fe-lsp/src/tests/launcher/managed.rs`: the
  managed pyrefly used when no `.venv` has one, and the `.venv` one when it
  does.

**ES-31. The eslint server: a built-in add-on spec.** Size m. Linux-OK.
- **Precedent:** `c68c3d209`, css-variables as a built-in add-on.
- **Scope:** `crates/fe-lsp/src/registry.rs`, `crates/fe-lsp/src/tests/registry.rs`,
  `crates/fe-lsp/src/tests/registry/eslint.rs` (new), `crates/fe-config/src/settings.rs`,
  `crates/fe-config/settings.schema.json`, `crates/fe-config/settings-template.toml`,
  `crates/fe-config/l10n/en-US/settings-template.ftl`, `crates/fe-config/l10n/en-US/settings.ftl`,
  `crates/fe-workbench/src/tests/lsp_add_ons.rs`, `crates/fe-lsp/tests/real_server.rs`,
  `scripts/lsp-real.sh`, `tools/lsp/package.json`, `tools/lsp/package-lock.json`.
- **Behaviour:**
  - `vscode-eslint-language-server --stdio` (from `vscode-langservers-extracted`,
    MIT) as an add-on for javascript (including `.jsx`), typescript and tsx.
  - It runs only when the root has `eslint.config.*` or `.eslintrc*`.
  - It loads the project's own eslint from `node_modules`, so it sets
    `project_local = ["node"]` and `loads_project_code` (§4.3). With the root's
    gate closed, it doesn't start.
  - Its command comes from ES-18's bundle, or the login PATH.
- **Depends on:** ES-4, ES-35; ES-18 for the managed copy.
- **New tests:** `crates/fe-lsp/src/tests/registry/eslint.rs` (including not
  started behind a closed gate), plus a `real_server_` case in the slow
  group.

**ES-35. Servers that load project code by themselves follow the gate.** Size s.
Linux-OK.
- **Precedent:** `c68c3d209`, a built-in spec field and its registry tests.
- **Scope:** `crates/fe-lsp/src/launcher.rs` (`ServerSpec::loads_project_code`),
  `crates/fe-lsp/src/registry.rs`, `crates/fe-lsp/src/tests/registry.rs`,
  `crates/fe-config/src/settings.rs`, `crates/fe-config/settings.schema.json`,
  `crates/fe-workbench/src/lsp.rs`.
- **Behaviour:** §4.3.
  - A spec with `loads_project_code` is held back by a closed gate.
  - typescript-language-server sets it. Behind a closed gate it gets
    `initializationOptions.tsserver.path` pointing outside the root, at the
    managed bundle's typescript or its own.
- **Depends on:** ES-29.
- **New tests:** `crates/fe-lsp/src/tests/registry/project_code.rs`, and a case
  in `crates/fe-workbench/src/tests/project_tools_write_gate.rs`.

**ES-36. Managed tools against overlapping write grants.** Size m. Linux-OK.
- **Precedent:** `d8cef88bd`, which acted on `fs.write` grants at grant time in
  the plugin host.
- **Scope:** `crates/fe-workbench/src/plugin_host.rs` (the grant path),
  `crates/fe-workbench/src/tools_overlap.rs` (new),
  `crates/fe-workbench/src/workbench.rs` (the module and startup hook),
  `crates/fe-workbench/l10n/en-US/extensions.ftl`,
  `crates/fe-workbench/src/tests/mod.rs`.
- **Behaviour:** §7.3's overlap rule.
  - Overlap is either canonical path containing the other: ancestor, equal or
    descendant.
  - Before a write grant, a newly trusted root or an opened root makes an
    overlapping root writable:
    1. launches and installs are refused;
    2. managed processes are stopped;
    3. ES-9's purge runs.

    Only then is the preopen made writable. Failing any step keeps it
    read-only.
  - It purges again when the overlap ends, and at startup before plugins
    load.
  - It answers whether managed tools are withheld, for ES-10.
- **Depends on:** ES-9, ES-29.
- **New tests:** `crates/fe-workbench/src/tests/tools_overlap.rs`:
  - a write grant on an ancestor root, and on a root inside an installed
    version: running managed processes stopped and versions purged before the
    preopen is writable, launches withheld, and status naming the plugin;
  - a program, `installed.toml` and a forged version tree all written during
    the grant: nothing from them runs after it ends; only a reinstall does;
  - a managed Node server running when the grant arrives, stopped before any
    plugin write lands;
  - a startup with a recorded overlapping grant purging before plugins load.

**ES-32. jdtls as a managed tool on the environment's Java.** Size m. Linux-OK.
- **Precedent:** `be32f275d`, jdtls's launch with bundles.
- **Scope:** `extensions/tools/jdtls/tool.toml`, `crates/fe-lsp/src/registry.rs`,
  `crates/fe-lsp/src/launcher.rs` (`runtime = "java"`: `JAVA_HOME`, then
  `PATH`, probed for version 21 or later), `crates/fe-lsp/src/lib.rs`,
  `crates/fe-lsp/src/tests/mod.rs`, `crates/fastedit/src/tool_install.rs`,
  `THIRD_PARTY.md`.
- **Behaviour:**
  - The upstream Eclipse tarball (EPL-2.0), with the entry of §5.3: the JVM
    flags and `-jar` are `runtime.args`, and the launcher jar is `program`.
  - The per-target `args` give `-configuration {data}/config`, and
    `data_seed` copies `config_<os>` into `<state>/tools/jdtls/<version>.data/`
    once, because the installed tree is never written.
  - It keeps today's java-debug bundles (`be32f275d`).
  - With no Java 21, the offer links the JDK installer instead.
- **Depends on:** ES-8, ES-10.
- **New tests:** `crates/fe-lsp/src/tests/launcher/java_runtime.rs`:
  - `JAVA_HOME` beats `PATH`;
  - Java 17 refused with the reason;
  - the config copy made once, from the target's own `data_seed`;
  - the jdtls invocation exactly: java, the runtime args ending in `-jar`, the
    launcher jar, `-configuration <data>/config`, then the spec's `-data`.

**ES-33. netcoredbg as a managed adapter.** Size s. Linux-OK.
- **Precedent:** `ddae282ec`.
- **Scope:** `extensions/tools/netcoredbg/tool.toml`, `crates/fe-dap/src/tests/registry.rs`,
  `THIRD_PARTY.md`.
- **Behaviour:** fetched from upstream, Samsung's GitHub release per OS (MIT).
  It supplies the `netcoredbg` command of D22's built-in spec.
- **Depends on:** the debugger record's D22 (the netcoredbg adapter spec, not
  landed), ES-14.
- **New tests:** a case in `crates/fe-dap/src/tests/registry.rs`: the managed
  netcoredbg resolves.

**ES-34. rust-analyzer's release binary as a managed tool, if Q7 is accepted.**
Size s. Linux-OK.
- **Precedent:** `ddae282ec`.
- **Scope:** `extensions/tools/rust-analyzer/tool.toml`, `crates/fastedit/src/tool_install.rs`
  (the single-file `gz` format), `crates/fastedit/src/tool_install_tests.rs`,
  `crates/fe-workbench/src/setup_prompt.rs`, `THIRD_PARTY.md`.
- **Behaviour:** from rust-lang/rust-analyzer's GitHub releases (MIT OR
  Apache-2.0). It's offered only when rustup isn't found; with rustup, ES-26's
  `rustup component add` is used. Not filed if the user answers no to Q7.
- **Depends on:** ES-9, ES-25, Q7.
- **New tests:** a `gz` case in `tool_install_tests.rs`, and a Set up case in
  `crates/fe-workbench/tests/setup_prompt.rs`: no rustup offers the binary;
  rustup offers the component.

### Phase 4: wasm packs

**ES-17. Lazy plugin activation by language.** Size m. Linux-OK.
- **Precedent:** `179f8a055`.
- **Scope:** `crates/fe-workbench/src/plugin_host.rs`, `crates/fe-workbench/src/plugin_format.rs`,
  `crates/fe-workbench/src/plugin_diagnostics.rs`, `kiln/crates/kiln-plugin/src/manifest.rs`
  (the `activation` key), `docs/plugins/authoring.md`.
- **Behaviour:** packs run without the preview (§11).
- **Depends on:** none.
- **New tests:** `crates/fe-workbench/src/plugin_activation_tests.rs`. No compile
  at launch; compile on the first Python buffer; a format during the compile
  falls through.

**ES-20. The ruff pack.** Size m. Linux-OK.
- **Precedent:** `fd3d61f70`.
- **Scope:** `extensions/plugins/ruff/{.gitignore,Cargo.toml,Cargo.lock,build.zsh,extension.toml,LICENSE,README.md,src/lib.rs,tests/logic.rs}`,
  `extensions/tools/ruff/tool.toml` (the built `ruff.wasm` is a release asset, not checked in, §11), `crates/fe-config/src/settings.rs` (the
  first-party limits default), `THIRD_PARTY.md`.
- **Behaviour:** the card records the component's size, cold and cached load,
  and p50/p99 format time in its Implementation notes.
- **Depends on:** ES-17, ES-8.
- **New tests:** `crates/fe-workbench/tests/first_party_ruff.rs`. `ruff.toml`
  line length honoured, lint diagnostics published, silent when the ruff server
  runs.

**ES-21. The biome pack.** Size m. Linux-OK.
- **Precedent:** `fd3d61f70`.
- **Scope:** `extensions/plugins/biome/{.gitignore,Cargo.toml,Cargo.lock,build.zsh,extension.toml,LICENSE,README.md,src/lib.rs,tests/logic.rs}`,
  `extensions/tools/biome/tool.toml` (the built `biome.wasm` is a release asset, not checked in, §11),
  `crates/fe-config/src/settings.rs`, `THIRD_PARTY.md`.
- **Behaviour:** built from biome 2.6.10 at rev
  `2bd04a2562b4930613dfdf6e394454fb67619f7a` (§11.1). Moving the pin is a card
  of its own.
- **Depends on:** ES-17, ES-8.
- **New tests:** `crates/fe-workbench/tests/first_party_biome.rs`.

**ES-23. Formatter precedence and linter activation.** Size m. Linux-OK.
- **Precedent:** `acc9589bc`.
- **Scope:** `crates/fe-workbench/src/lsp_format.rs`, `crates/fe-workbench/src/plugin_format.rs`,
  `crates/fe-workbench/src/external_format.rs`, `crates/fe-workbench/src/lsp.rs`,
  `crates/fe-workbench/src/plugin_diagnostics.rs`, `crates/fe-workbench/src/lint_activation_tests.rs` (new).
- **Behaviour:** §11.3's five steps, §11.5's linters, and the JS/TS row of §12:
  - a project's own prettier, then a project's own biome;
  - then the **managed prettier** (ES-18's bundle), used only when the root has
    a prettier config and its `node_modules` has no prettier;
  - then the biome pack;
  - within a step, each eligible candidate in turn before the next step;
  - linters by §11.5, apart from the formatter, each under its own source.
- **Depends on:** ES-4, ES-17, ES-18; ES-31 for the eslint-server cases.
- **New tests:** `crates/fe-workbench/src/format_precedence_tests.rs`:
  - each step in order;
  - the managed prettier only with a prettier config and no project copy;
  - with the biome and ruff packs **and** the managed prettier all installed:
    a JS root with `biome.json` gets the biome pack through the plugin host,
    one with `.prettierrc` gets prettier as a Node command line, one with both
    gets prettier, one with neither gets the language server, and a Python
    root with `ruff.toml` gets the ruff pack;
  - a chosen tool that's unavailable (its runtime missing) falling to the next
    candidate in its step, else the next step: a JS root with `.prettierrc` and
    `biome.json` and no usable Node formats with the biome pack, and one with
    only `.prettierrc` and no usable Node gets the language server;
  - a wasm pack never handed to the process launcher.
- **New tests:** `crates/fe-workbench/src/lint_activation_tests.rs`:
  - a JS root with `biome.json` only: biome diagnostics; with `.prettierrc`
    too, it formats with prettier and still lints with biome;
  - with `eslint.config.js` and `biome.json`: eslint's diagnostics only on a
    `.js`, `.jsx`, `.ts` and `.tsx` file, biome's still on a `.json` and a
    `.css` file in the same root, and both, each under its own source, when
    `biome.json` sets `linter.enabled`;
  - the eslint server stopping or behind a closed gate: biome lints again,
    and its diagnostics clear when the server starts;
  - the ruff pack silent while the ruff server runs, and linting without a
    config otherwise;
  - a `biome.json` the pack can't load: a status, no diagnostics;
  - Q14 (§11.5) settled with tests, starting from its preferred answer: a pack
    lint in flight when the eslint or ruff server starts or stops.

### Phase 5: ecosystems and first open

**ES-24. Ecosystem table and detection off the main thread.** Size m. Linux-OK.
- **Precedent:** `c1960e361`.
- **Scope:** `crates/fe-project/src/folder_markers.rs`, `crates/fe-project/src/tests/folder_markers.rs`,
  `crates/fe-project/src/tests/mod.rs`, `extensions/ecosystems/ecosystems.toml`
  (new), `crates/fe-workbench/src/ecosystems.rs` (new), `crates/fe-workbench/src/lib.rs`,
  `crates/fe-workbench/src/tests/mod.rs`.
- **Depends on:** none.
- **New tests:** `crates/fe-workbench/src/tests/ecosystems.rs`. Each table row
  detected; a two-ecosystem root; detection never on the main thread.

**ES-25. The Set up toast on first open.** Size m. Linux-OK, plus a Mac look.
- **Precedent:** `22d89eb24`.
- **Scope:** `crates/fe-workbench/src/setup_prompt.rs` (new), `crates/fe-workbench/src/install_offer.rs`,
  `crates/fe-workbench/src/grammar_prompt.rs`, `crates/fe-workbench/src/lib.rs`,
  `crates/fe-workbench/l10n/en-US/tools.ftl`, `crates/fastedit/src/main.rs`.
- **Behaviour:** §12's toast. Set up also installs the ecosystem's missing
  grammars from the grammar offers, and the grammar prompt then holds back
  for that root.
- **Depends on:** ES-24, ES-13, ES-3, ES-28.
- **New tests:** `crates/fe-workbench/tests/setup_prompt.rs`. Not offered before
  the root is `Final`; Not now for the session; Don't ask persisted per ecosystem;
  untrusted root never asked.

**ES-26. Toolchain-run installs: rustup component, go install, dotnet tool.** Size
s. Linux-OK.
- **Precedent:** `07bdc45fe`, a task in a tab.
- **Scope:** `crates/fe-workbench/src/setup_prompt.rs`, `crates/fe-workbench/src/task_run.rs`,
  `extensions/ecosystems/ecosystems.toml`.
- **Depends on:** ES-25.
- **New tests:** `crates/fe-workbench/src/task_run_tests.rs` cases. The servers
  waiting on the command resolve again when it exits 0.

**ES-27. Format on save by default from a project's formatter config.** Size s.
Linux-OK.
- **Precedent:** `acc9589bc`.
- **Scope:** `crates/fe-workbench/src/workbench.rs`, `crates/fe-workbench/src/workbench_root.rs`,
  `crates/fe-workbench/src/lsp.rs`, `crates/fe-workbench/src/ecosystems.rs`.
- **Depends on:** ES-24.
- **New tests:** `crates/fe-workbench/src/tests/format_on_save_default.rs`.
  `biome.json` turns it on; an explicit `false` in either layer wins;
  `pyproject.toml` without `[tool.ruff]` doesn't count.

### Phase 6: the startup check

**ES-22. Startup waits for nothing: a slow shell, a slow mise and a pending
install don't move the first frame.** Size s. Linux-OK, plus the Mac's `--perf`
numbers.
- **Precedent:** `8817c6797`.
- **Scope:** `crates/fastedit/src/perf.rs`, `crates/fastedit/src/perf_budgets.rs`,
  `crates/fastedit/src/perf_budgets_tests.rs`, `crates/fe-host/src/lib.rs` (the
  `main_thread` guard), `PERF.md`.
- **Depends on:** ES-1, ES-9 and the env cards. It can land early, with
  whichever of those have landed, and grow with them.
- **New tests:** `crates/fastedit/tests/startup_waits_for_nothing.rs`.

### Order

1. ES-4, ES-6, ES-7, ES-12, ES-17, ES-24 and ES-29 depend on nothing new and
   can start at once. ES-35 follows ES-29, and ES-36 follows ES-9 and ES-29.
2. The env cards, then ES-1, ES-28, ES-3 and ES-2.
3. ES-9 and ES-10 open phase 3's UI cards and the tool entries ES-30 and
   ES-32; ES-31 follows ES-18. ES-33 waits for D22, and ES-34 for the user's
   answer to Q7.
4. ES-22 follows the first of each part.

**Decision.** There are 36 cards, all s or m, in six phases, with the precedents,
dependencies and test files above. T1860 is superseded, T1867 is rescoped to
ES-15, T2314 is kept and the env cards are kept as filed. **This card files
none of them**: the lead files them after the user's ruling.

## 15. Out of scope and open questions

**Out of scope:**

- Bundling any server, adapter or runtime in the app. That was Q2 (c), and it
  stays rejected.
- Installing language toolchains: rustup, Go, a JDK, .NET, Python. They stay the
  user's, and Tenmoku runs their installers only as §12's visible toolchain-run
  installs.
- Updating anything without a click.
- Ecosystems beyond the six in §12. Ruby and PHP get only the lookup in §4.2.
- A Windows login environment. Windows has no login shell, and the env cards
  decide what it captures.
- Remote installs, until the remote host runs programs.

**Open questions for the user:**

1. **Q1. Settled in review: direnv's other watched files.** `DIRENV_WATCHES` is
   decoded, and its files are watched, but **only to know when to run the layer
   again** (§3.2). Nothing is recorded for consent: the project layer's inputs
   are guarded by the root's write gate (§4.3), not by per-file records. Its
   open edges are Q8 to Q10. No question remains here.
2. **Q2. Asking after `npm install`.** Under T2314's rule, a changed
   `node_modules/.bin` program asks again: one prompt per root (§4.3).
   - Recommended: keep asking, as T2314's rule says, so what runs stays
     visible.
   - The alternative is to accept changes silently while the root's write gate
     is open. That's safe, because only the user's own tools can have written
     there, but less visible.
   - Either way, a sandboxed plugin's writes are contained by the gate, not by
     this prompt.
3. **Q3. Wasm packs on Windows.** Windows never trusts the compile cache, so it
   pays a 4 to 15 s cold compile on the first Python or JS file of every launch
   (§11).
   - Recommended: accept for now, since formatting falls through meanwhile, and
     file a card to trust a cache directory whose ACL only the user can write.
4. **Q4. Managed JDK and .NET.** jdtls needs JDK 21, and csharp-ls and netcoredbg
   need .NET.
   - Recommended: not managed. They're toolchains, and the hint links the
     official installer.
5. **Q5. Remote windows.** Once the remote host runs programs, installs go to
   the remote host's state directory through tenmoku-server, on a click in the
   local window.
   - Recommended: yes. A follow-up card after remote process spawning.
6. **Q6. A pack over 64 MiB.** If ES-20 or ES-21 measures a component whose
   archive exceeds the plugin cap, the choice is:
   - raise the cap for `kind = "wasm-plugin"` entries in `tools.json` only;
   - or trim the pack, for example by dropping biome's less common languages.

   Recommended: trim first.
7. **Q7. rust-analyzer without rustup.** Should Set up download the
   rust-analyzer release binary (MIT OR Apache-2.0) when rustup isn't found?
   - Recommended: yes, as a native tool. rustup's component is used whenever
     rustup is present, since it matches the toolchain.

**Open questions owned by the implementation cards.** These are the write gate's
edges, set out in §9 with their preferred fail-closed answers. Per the lead's
decision of 2026-12-10, they go to the owning cards, not to the user:

8. **Q8. Write grants still active after the gate reopens**, including
   formatter configuration and TypeScript plugins that run project code.
   Owner: Mac T2470 (with Mac T2469 for the project layer).
   - Preferred answer: Allow Project Tools Again is refused while any write
     grant reaching the root is active.
   - Code-valued formatter configs and TypeScript plugins count as project
     tools, so a closed gate stops them too.
9. **Q9. A granted plugin adding a sourced direnv or mise script.** Owner:
   Mac T2469.
   - Preferred answer: the layer runs only with no active write grant.
   - Reopening is a re-trust that defaults to Keep Closed.
10. **Q10. Resolutions in flight when a grant arrives or the gate closes.**
    Owners: Mac T2469 (project layer) and Mac T2470 (runs and adapters).
    - Preferred answer: a grant takes effect only after its gates have closed,
      in one locked step. The generation is bumped, in-flight project-layer
      processes are killed, stale results are rejected, and project-local
      servers are stopped.

**Open questions on the tools-directory overlap.** These are §7.3's edges, set
out in §9 with their preferred fail-closed answers. Per the lead's decision of
2026-12-10 (round 3), they go to Mac T2470, not to the user:

11. **Q11. A forged install that a crash leaves behind**, after an overlap ends
    by a crash and the app restarts without that root open. Owner: Mac T2470.
    - Preferred answer: per-file SHA-256 in the signed `tools.json`, checked
      before the first launch of each version in every app session.
    - Nothing on disk is trusted.
12. **Q12. Installs in flight when a grant arrives.** Owner: Mac T2470.
    - Preferred answer: the grant path cancels and joins in-flight installs,
      and discards their staging, before the preopen turns writable.
    - A commit re-checks the overlap under the lock.
13. **Q13. A plugin replacing the tools lock file.** Owner: Mac T2470.
    - Preferred answer: a lock outside every workspace (a Linux abstract
      socket, a named kernel object on macOS and Windows).
    - A file lock's inode is checked after it's taken, failing closed.

**Open question owned by the linter card.** This is §11.5's edge, per the
lead's decision of 2026-12-11; it goes to ES-23, not to the user:

14. **Q14. A pack lint in flight when a server starts or stops.** A biome or
    ruff pack lint started before the eslint or ruff server's start could
    publish after the clear and bring the duplicates back. Owner: ES-23.
    - Preferred answer: each lint run carries the generation of the latest
      server-start clear for its root, and a result from an older generation
      is dropped, never published.

**Decision.** The out-of-scope items above stay out. Q2 to Q7 go to the user with
the recommendations shown (Q1 was settled in review). Q8 to Q10 go to Mac T2469
and Mac T2470, Q11 to Q13 to Mac T2470, and Q14 to ES-23. Their cards settle them with tests,
starting from the preferred answers. The cards Q2 to Q7 touch (ES-5, ES-17, ES-20, ES-21, ES-24 and ES-34)
are filed with the recommended answer unless the user rules otherwise.
