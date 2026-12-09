# The first five minutes: a fresh-install audit (T444)

What a person sees in the first five minutes after opening a Rust, Python or
TypeScript folder on a fresh install. The goal (USER, 11-26) is that each one
works and looks right with no setup: highlighting, the language server,
completion, tests, the debugger and the theme. This file records three Linux
passes, ranks the gaps, proposes one card for each gap for the lead to file,
and lists what still needs a Mac pass. This lane files no cards.

## Status

**Linux passes done.** The Mac pass ([below](#for-the-mac-pass)) and a pass
with Node and uv installed ([Not covered](#not-covered)) are still to do.

## Setup

### Host

| | |
| --- | --- |
| Host | `neon`: Intel Xeon E-2386G, 12 threads, 62 GB |
| OS | Ubuntu 26.04.1 LTS, Linux 7.0.0-44-generic x86_64 |
| Display | Xvfb 1280×800×24 with Mesa's software Vulkan, driven by `.claude/skills/run-fastedit-linux/driver.sh` (xdotool) |
| Tenmoku | `0.4.0-preview.1`, debug build of `5cbcf5c7e` (2026-12-02), the T444 spec commit on `19528a619` |
| Date | 2026-12-02, 07:34 to 07:46 host time; a second pass on 2026-12-09, 02:51 to 02:53, with the same build, for TypeScript step 3, Runs and Changes, and for Rust step 4 |
| Fonts | DejaVu Sans, Sans Mono and Serif only; no emoji font |

### Tools the steps need

What a login shell finds on the `PATH` the app was given
(`~/.cargo/bin:~/.local/bin:/usr/local/bin:/usr/bin:/bin`). The host is a
build server, not a developer desktop. Downloading Node and uv into a scratch
folder for this lane was refused (the lane may not fetch and run binaries from
the internet), so the Python and TypeScript passes ran with what the host
already had. They show what the app tells someone whose tools aren't
installed yet. They don't show those languages working.

| Tool | Step | Present | Version |
| --- | --- | --- | --- |
| rustup | Rust toolchain | yes | 1.29.1, with **no default toolchain** (see note) |
| cargo / rustc | Rust build, tests | yes | 1.98.1 (through the project's `rust-toolchain.toml`) |
| rust-analyzer | Rust server | yes | 1.98.1 (48a229c 2026-09-01), the rustup component |
| lldb-dap | Rust debugger (Tenmoku's first choice) | **absent** | |
| codelldb | Rust debugger (second choice) | **absent** | |
| python3 | Python | yes | 3.14.4; there is no `python` command |
| uv | Python project manager | **absent** | |
| `.venv` | Python environment | yes | made with `python3 -m venv` because uv was absent; it has pip but not pytest |
| pytest | Python tests | **absent** (not in `.venv` or on the system) | |
| pyrefly | Python server (Tenmoku's default) | **absent** | |
| ty | Python server (option) | **absent** | |
| pyright / basedpyright | Python server (option; spec names it) | **absent** (neither) | |
| ruff | Python add-on server | **absent** | |
| debugpy | Python debugger | **absent** (not in `.venv` or on the system) | |
| node / npm | TypeScript runtime, Vite, Vitest | **absent** | |
| typescript-go (`tsc --lsp`) | TypeScript server (Tenmoku's default) | **absent** | |
| typescript-language-server | TypeScript server (option; spec names it) | **absent** | |
| js-debug | TypeScript debugger | **absent**; Tenmoku doesn't ship it (deferred, D23 in `crates/fe-dap/src/registry/builtin.rs:14`) | |
| git | Git | yes | 2.53.0 |

Note: rustup has no default toolchain on this host, so `cargo` fails outside
a folder that pins one. The Rust project pins `1.98.1` in its own
`rust-toolchain.toml` (the repo's), which is how a team project usually looks.
A real fresh rustup install sets `stable` as the default, so this is a host
quirk and not a gap.

### The fresh profile

Each language had its own new profile. A wrapper exported
`TENMOKU_CONFIG_DIR`, `TENMOKU_STATE_DIR`, `XDG_CACHE_HOME` and
`XDG_DATA_HOME` pointing at a new empty folder, and set `TENMOKU_NO_IPC=1`.
It then ran `target/debug/tenmoku <project>` through the skill's driver
(`FE_BIN`, display `:71`). There was no settings file, no state, no grammar
cache and no extensions. The setup wizard showed every time, which confirms
the profile was fresh.

### The projects

Each project is a git repository with one commit. After the commit, one file
was changed and an untracked `NOTES.md` was added, so the Git surfaces have
something to show.

- **Rust** `rustws/`: a cargo workspace (`resolver = "3"`) with `shapes`, a
  library holding `Rect` and two `#[test]`s, and `app`, a binary that uses
  it. It also has `Cargo.lock` and `rust-toolchain.toml`. `cargo test`
  passes 2 tests outside the app.
- **Python** `pyproj/`: a uv-layout package project. `pyproject.toml` has
  `[project]`, `uv_build` as the build backend and
  `[dependency-groups] dev = ["pytest>=8"]`, plus `.python-version`,
  `src/greet/__init__.py` and `tests/test_greet.py` with two tests. The
  `.venv` was made with `python3 -m venv` because uv was absent, so pytest
  isn't installed.
- **TypeScript** `tsapp/`: Vite's `vanilla-ts` template written out by hand:
  `package.json` with `vite`, `vitest` and `typescript ~5.9` as dev
  dependencies and `dev`, `build`, `preview` and `test` scripts, plus
  `tsconfig.json`, `index.html`, `src/main.ts`, `src/counter.ts` and
  `src/counter.test.ts` (Vitest `describe`/`it`). `node_modules` is absent,
  because there is no npm.

## Timelines

The `+s` column counts from the wrapper's `exec` of the app. It includes the
time the driver (and I) took between steps, so it is not app latency. App
latencies are given in the text.

### Rust

| Host time | +s | Step | What happened |
| --- | --- | --- | --- |
| 07:34:42 | 0 | 1 | Launch. |
| 07:34:44 | +1.8 | 1 | First frame: the setup wizard (Appearance), with the **folder trust prompt on top of it**. The project tree is already drawn, with icons. ![first launch](xv8h6aqmft-rust-01-first-launch.png) |
| 07:34:51 | +8.9 | 1, 8 | Pressing Enter, meant for the trust prompt's default button, **moved the wizard underneath to its next page (Font)**. The trust prompt was still up. ![Enter moved the wizard](xv8h6aqmft-rust-02-enter-moved-wizard.png) |
| 07:34:57 | +15.1 | 1 | Clicked Trust Folder. Then the wizard pages: Font, Keyboard (two buttons on an otherwise empty page), Editing, Ready. No page mentions languages or tools. |
| 07:35:17 | +34.6 | 1, 2, 5 | Start Editing, then Go to File `lib.rs`. **Highlighted at once.** The test lenses (`▷ Run tests`, `▷ Run test · Debug`) were there in the same frame. The status bar said `rust-analyzer: indexing Indexing`, with a progress item `Indexing 4/22`. ![first file](xv8h6aqmft-rust-04-first-file.png) |
| 07:35:22 | +39.8 | 2 | rust-analyzer was ready (log `quiescent true`) **within 5 s of opening the file**. Nothing was asked; rust-analyzer was found through rustup. |
| 07:35:47 | +65.1 | 3 | Completion in `app/src/main.rs` after `rect.is`: `is_square()` came first, but its row shows the signature twice (`fn(&self) -> bool fn(&self) -> bool method`). Two buffer words from `lib.rs` (`Word in lib.rs`) followed it after the `.`. A transient `Syntax Error: expected SEMICOLON` was shown inline while typing. Inlay hints were on. ![completion](xv8h6aqmft-rust-05-completion.png) |
| 07:36:02 | +79.6 | 3, 8 | Hover (Ctrl+K Ctrl+I) on `area()`: the signature, the doc comment and `2 callers`. The pinned card's footer marker is a **box glyph**: `gpui-hover-pinned = 📌` (`crates/fe-gpui/l10n/en-US/hover.ftl:13`), and this host has no emoji font. ![hover](xv8h6aqmft-rust-06-hover.png) |
| 07:36:45 | +123.3 | 3, 8 | F12 opened `lib.rs` at `area`. The status bar's left end then read only **`by language server`** (`workbench-navigation-source`, `crates/fe-workbench/l10n/en-US/navigation.ftl:15`), a fragment with no subject. ![after F12](xv8h6aqmft-rust-07-definition.png) |
| 07:37:00 | +137.9 | 3, 7 | F2 renamed `rect` to `shape` across the function (an inline prompt: "Enter to rename, Escape to cancel"). The gutter marks showed blue for modified lines and green for added ones. |
| 07:37:22 | +159.8 | 3, 8 | After a type error and a save, Problems listed rustc's and rust-analyzer's diagnostics. rustc's related note `expected due to this` comes first as its own row (hollow diamond), ahead of the `mismatched types` error it belongs to. The note also shows again as that error's child. ![problems](xv8h6aqmft-rust-08-problems.png) |
| 07:37:40 | +178.4 | 5 | Clicked `▷ Run test` on `area_multiplies_the_sides`: a terminal tab `Test: area_multiplies_the_sides ✓`, and **the test passed in under 2 s** (`1 passed; 1 filtered out`). No guidance was needed. ![run test](xv8h6aqmft-rust-09-run-test.png) |
| 07:37:58 | +196.1 | 5, 8 | Looked for Runs in the palette: typing `runs` puts **Configure User Snippets** first, above every `Runs:` command, and there's no "Runs: Show" among them. The TypeScript pass shows the same ranking (`ts-02`). |
| 07:38:10 | +207.9 | 5, 8 | Runs (from the rail): `✓ Test: area_multiplies_the_sides — Exited with code 0 — 29s`. It gives no test count, and `29s` is how long ago the test ran, not how long it took, which a reader can't tell. ![runs](xv8h6aqmft-rust-10-runs.png) |
| 07:38:23 | +221.1 | 5, 6, 8 | Clicked `Debug`. Tenmoku first ran `cargo test -p shapes --lib --no-run --message-format=json-render-diagnostics` in a new terminal tab and showed **cargo's raw JSON**. That tab opened a second tab row under the first. Only after the build did a toast say **`Can't start Test: area_multiplies_the_sides` / `lldb-dap isn't installed: lldb-dap wasn't found on your login`**, cut off mid-sentence. ![debug test](xv8h6aqmft-rust-11-debug-test.png) |
| 07:38:37 | +234.9 | 6, 8 | The notification centre cuts the same message even shorter (`wasn't found o…`). The rest of the hint (`dap-hint-lldb-dap` in `crates/fe-dap/l10n/en-US/debug.ftl:51`: "It comes with LLVM … install one, or set debug.adapters.lldb-dap.command") **can't be read anywhere in the UI**, and nothing can be clicked. ![notifications](xv8h6aqmft-rust-12-notifications.png) |
| 07:38:46 | +244.1 | 7 | Changes panel: `NOTES.md U` and `main.rs app/src M`, with a commit box. A side-by-side diff opened from the row, with "Change 1 of 2" navigation. ![changes and diff](xv8h6aqmft-rust-13-changes-diff.png) |
| 07:39:13 | +270.9 | 7, 8 | Typing `blame` in the palette ranks `Debug: Select Callee Frame` and `Debug: Select Caller Frame` above the three Git blame commands. Git: Toggle Blame Annotations then worked (`7 minutes ago Audit`). The uncommitted lines get an empty blame column. ![blame](xv8h6aqmft-rust-14-blame.png) |
| 12-09 02:53:06 | (relaunch, new profile) | 4 | **Environment: the project's toolchain was found.** Rust has no `.venv` or `node_modules`; its environment is the toolchain that `rust-toolchain.toml` pins. The running rust-analyzer was `~/.rustup/toolchains/1.98.1-x86_64-unknown-linux-gnu/bin/rust-analyzer`, with `RUSTUP_TOOLCHAIN=1.98.1-…` and `RUSTUP_TOOLCHAIN_SOURCE=toolchain-file` in its environment: Tenmoku ran the rustup proxy from the login PATH in the project folder, and rustup picked the pinned toolchain. Run Test's `cargo` resolved the same way: it passed, and this host has no default toolchain, so an unpinned `cargo` would have failed. Nothing about the toolchain is shown in the UI, and nothing needed to be. Ready (`quiescent true`) 8 s after opening `lib.rs`. |

Theme and icons: Tenmoku's dark theme throughout. Each file shown had an icon,
and the right one: folders, `.gitignore`, `Cargo.lock`, `Cargo.toml`,
`NOTES.md`, `rust-toolchain.toml`, `.rs`, and `target` as a build folder. The
tree's Git colours and badges (`M`, `U`, and a dot on changed folders) agreed
with the Changes panel.

### Python

| Host time | +s | Step | What happened |
| --- | --- | --- | --- |
| 07:39:40 | 0 | 1 | Launch: the wizard with the trust prompt on top again, as in Rust. Trust Folder, then Skip setup. |
| 07:39:43 | +3.9 | 1, 8 | The Start page, with `pyproj` listed under Recent Folders although it's the folder already open. |
| 07:39:53 | +13.3 | 1 | Go to File `__init__.py`: **highlighted at once**. The gutter showed the added `whisper` function. |
| 07:39:58 | +18.6 | 2, 4, 8 | **No Python server.** The status bar's left item, in red: `pyrefly (.venv): stopped: pyrefly not found in /…/pyproj/.venv/bin or on PATH;`. So the `.venv` was detected and searched. The text runs past the window's edge with no ellipsis and **pushes Ln/Col, encoding and language out of the status bar**. No toast and no offer to install. ![server missing](xv8h6aqmft-py-01-server-missing.png) |
| 07:40:06 | +26.7 | 2, 8 | Clicking the item opens a `pyrefly Log` tab whose breadcrumb reads `untitled`. Its third line holds the only guidance, past the right edge (lines don't wrap): **`install it with pip install pyrefly`**. That's wrong for a uv project, whose `.venv` has no pip (`uv add --dev pyrefly` or `uv tool install pyrefly` would work). ty and pyright, the alternatives, aren't mentioned. ![server log](xv8h6aqmft-py-02-server-log.png) |
| 07:40:26 | +45.9 | 3 | With no server, F12 on `greeting` still went to its definition, and completion offered buffer words (`greeting text`). There was no hover, rename or diagnostics, as expected. |
| 07:40:41 | +61.0 | 5 | `tests/test_greet.py`: `▷ Run test · Debug` lenses on both tests, although pytest isn't installed. |
| 07:40:49 | +69.1 | 4, 5, 8 | Run test: a toast **`Couldn't start Test: test_greeting`, with no reason**. The reason is only in the log: `Failed to spawn command 'python': No such file or directory`. **The lens runs a bare `python -m pytest`** (`crates/fe-workbench/src/test_runnables.rs:959`), not the `.venv`'s interpreter that Run Task uses (`fe_dap::registry::python_interpreter`, decision `7enr7hxm2k`). This host, like macOS, has only `python3`. |
| 07:41:20 | +100.2 | 5, 8 | Runs: `✗ Test: test_greeting — Stopped without an exit code`. Opening it shows an **empty detail pane** with only a progress bar and no reason. ![run test](xv8h6aqmft-py-03-run-test.png) |
| 07:41:24 | +104.3 | 6, 8 | Debug on the lens: a toast **`The debug adapter debugpy exited`**, again with no reason (the log: exit code 1, because debugpy isn't in the `.venv`). The Debug Console says `Start a session to evaluate expressions.`. The `dap-hint-debugpy` install hint is never shown, because a Python *was* found. ![debug test](xv8h6aqmft-py-04-debug-test.png) |
| 07:41:36 | +116.7 | 3, 8 | Problems: **`No problems ✓ / Errors and warnings in the open files show here`** although no server is checking Python. The TypeScript pass shows the same empty state next to a visible syntax error (`ts-07`). |
| 07:45 | (relaunch) | 7 | Changes panel (`NOTES.md U`, `__init__.py M`), gutter marks, diff and blame all worked. Toggling blame in the side-by-side diff puts the blame column between the two panes and clips the right pane's text. |

Icons: `.venv` folder, `src` and `tests` folders (tests has a tick), `.py`,
`.python-version` (Python), `pyproject.toml` (package), `.gitignore` and
`README.md` were all right.

### TypeScript

| Host time | +s | Step | What happened |
| --- | --- | --- | --- |
| 07:41:48 | 0 | 1 | Launch: the wizard with the trust prompt on top, as before. Trust Folder, then Skip setup. |
| 07:41:55 | +7.5 | 1 | Go to File `counter.test.ts`: **highlighted at once**. |
| 07:42:01 | +12.9 | 2, 4, 5, 8 | **No TypeScript server**: `typescript-go: stopped: typescript-go not found`, in red, with **no install hint at all** (its spec has no `install`, `crates/fe-lsp/src/registry.rs` builtin specs). The command looked for is `tsc --lsp --stdio`. `node_modules/.bin` is never searched, by design (`crates/fe-lsp/src/launcher.rs:786`), although a Python server *is* found in a trusted folder's `.venv/bin`. **No test lens** on the Vitest file: `TEST_LANGUAGES` is Rust, Go and Python (`crates/fe-workbench/src/test_runnables.rs:41`). ![server missing, no lenses](xv8h6aqmft-ts-01-server-missing.png) |
| 07:42:11 | +22.7 | 2, 8 | The `typescript-go Log` tab: `typescript-go has written no output.` and the same status, with the `untitled` breadcrumb. |
| 07:42:12 | +24.6 | 5, 8 | Typing `run task` in the palette puts `Tasks: Rerun Last Task` first and `Tasks: Run Task…` third, so Enter gave the toast `No task has run yet`. ![palette](xv8h6aqmft-ts-02-palette-run-task.png) |
| 07:42:26 | +37.9 | 5, 8 | Run Task… lists the four npm scripts. Each row repeats its command in the detail (`npm run test   npm · npm run test`). |
| 07:42:34 | +46.2 | 5, 8 | `npm run test`: toast **`Couldn't start npm run test`, with no reason** (log: `Failed to spawn command 'npm'`). Decision `7enr7hxm2k` expected "running it says so" for a missing `uv` or `npm`; it doesn't. ![npm test](xv8h6aqmft-ts-03-npm-test.png) |
| 07:42:50 | +62.1 | 6, 8 | F5: the picker's only row is `No launch configurations: add one to .tenmoku/launch.toml`. It looks selected, but **Enter does nothing**: no file is made or opened. There's no JavaScript adapter to choose either way. ![debug start](xv8h6aqmft-ts-04-debug-start.png) |
| 07:43:01 | +73.4 | 7 | `counter.ts`: gutter mark on the added comment line, and blame worked (`11 minutes ago Audit`). The tree showed `M` and `U`. |

A second pass on a new profile covered step 3, Runs and the Changes panel.
`+s` counts from this launch.

| Host time (12-09) | +s | Step | What happened |
| --- | --- | --- | --- |
| 02:51:05 | 0 | 1 | Launch: the wizard with the trust prompt on top. Trust Folder, then Skip setup. |
| 02:51:21 | +16 | 1, 2 | Go to File `main.ts`: highlighted at once; `typescript-go: stopped: typescript-go not found` again. |
| 02:51:29 | +24 | 3 | **Completion falls back to buffer words.** Typing `setu` on a new line offers one row, `setupCounter`, marked `text`. After `document.q` the only row is `querySelector`, also `text`, because it's a word in this file; there are no DOM members. ![word completion](xv8h6aqmft-ts-05-completion-words.png) |
| 02:51:46 | +41 | 3, 8 | **Hover does nothing.** Ctrl+K Ctrl+I on `setupCounter` shows no card and no message. |
| 02:51:52 | +47 | 3, 8 | **Go to definition falls back to search.** F12 on `setupCounter` opened `counter.ts` at `export function setupCounter`, and the status bar's left end read only `by search` (the same fragment as Rust's `by language server`). |
| 02:51:58 | +53 | 3, 8 | **Rename is refused in a modal.** F2 opens a centred dialog, `No language server for this file`, with one OK button. It doesn't name the server or say it's missing, and hover, a moment before, said nothing at all. ![rename](xv8h6aqmft-ts-06-rename-no-server.png) |
| 02:52:11 | +66 | 3, 8 | **Problems: `No problems` next to a syntax error.** With `let counter = 0: string` saved, Problems (Ctrl+Shift+M) shows a tick and `No problems`, with 0 errors in its counters. Nothing in the editor marks the line either. ![problems](xv8h6aqmft-ts-07-problems-syntax-error.png) |
| 02:52:34 | +89 | 5, 8 | Typing the exact title `Tasks: Run Task` in the palette still ranks `Tasks: Rerun Last Task` first and `Tasks: Run Task…` third. From Run Task…, `npm run test`: `Couldn't start npm run test`, no reason, as before. |
| 02:52:40 | +95 | 5, 8 | **Runs** (rail): `✗ npm run test — Stopped without an exit code — 8s`. No reason, as for Python. |
| 02:52:46 | +101 | 7 | **Changes panel** (Ctrl+Shift+G): `NOTES.md U` and `counter.ts src M`, with the commit box, as in the other two projects. |

Icons: `.ts` (TS), `package.json` (npm-style), `tsconfig.json`, `index.html`,
`.gitignore` and `NOTES.md` were all right.

## Verdicts

The target: working completion and a passing Run Test, with at most one click
of guidance.

| Language | Verdict | Why |
| --- | --- | --- |
| Rust | **Yes** | Completion, hover, go to definition, rename and diagnostics worked within 5 s of opening a file, with nothing asked. Run Test passed from the lens in under 2 s. The only clicks before the first file were Trust Folder and the setup wizard (Skip setup), and neither is language guidance. Debug Test fails on a host without lldb-dap or codelldb, and its guidance can't be read (G6a, G6b, G11a). |
| Python | **No** | No server runs until one is installed, and the only guidance is in a log tab past the right edge, telling a uv user to run pip (G4a, G4b). Even with pytest in the `.venv`, the lens runs whatever `python` is on the PATH instead of `.venv/bin/python` (G1). That fails outright on macOS and Ubuntu, which ship only `python3`, and runs the wrong interpreter elsewhere. Every failure toast leaves out its reason (G3, G7a). |
| TypeScript | **No** | There is no Run Test at all: Vitest has no lens (G2). The only route is Run Task → `npm run test`, which starts Vitest in watch mode (`"test": "vitest"`), so it never reports a pass in Runs (not checked here, because npm is absent). The default server, typescript-go, gives no install hint and isn't looked for in `node_modules/.bin` (G5a, G5b). Without it, completion is buffer words only, go to definition works by search, hover is silent, rename is refused in a modal and Problems reports none (G10, G14). There's no JavaScript debugger (D23). |

## Gap list

Ranked by how much each stands between a fresh install and the target. "Seen"
means in this audit on Linux; the numbers are the timeline rows above.
Severities: **blocker** (the target can't be met), **high** (the user is
stuck or misled), **medium** (works, but reads unfinished or costs a detour),
**low** (polish).

A gap whose parts can be fixed apart is split into cards a, b and c under
one number; the parts stay together in the ranking, and each card has its
own severity.

### G1. Python Run Test ignores the `.venv` (blocker)

- **What the user sees:** clicking `▷ Run test` gives `Couldn't start Test:
  test_greeting`. On a machine with a `python` on the PATH, it runs that
  interpreter, which doesn't have the project's pytest or the project.
- **Reproduce:** a project with `.venv/bin/python` and a pytest file, on a
  host with no `python` command (macOS, Ubuntu). Click Run test.
  `test_runnables.rs:959` builds `["python", "-m", "pytest", …]`.
- **Proposed card:** *Run Test and Debug Test for pytest use the project's
  interpreter.* Scope: `crates/fe-workbench/src/test_runnables.rs` (`pytest`,
  `resolve_test`) and its tests. Criteria: the program is
  `fe_dap::registry::python_interpreter(root, …)`, as Run Task's is
  (`.venv/bin/python`, else `python3`); with a `uv.lock` it is
  `uv run pytest …`, as Run Task does; a test proves a `.venv` project runs
  `<root>/.venv/bin/python -m pytest <node_id>`. **linux-ok.**

### G2. No test lens or Run Test for Vitest (blocker)

- **What the user sees:** a `counter.test.ts` with `describe`/`it` and no
  lens. The only way to run the tests is Run Task → `npm run test`, which
  starts Vitest's watch mode and never finishes.
- **Reproduce:** a Vite + Vitest project; open a `*.test.ts`.
  `TEST_LANGUAGES = ["rust", "go", "python"]` (`test_runnables.rs:41`).
- **Proposed card:** *Test lenses and Run Test for Vitest (and Jest).* Scope:
  `crates/fe-workbench/src/test_runnables.rs`, the test matcher for its
  output, and tests. Criteria: `describe`, `it` and `test` blocks in
  `*.test.*` and `*.spec.*` files in TypeScript, TSX and JavaScript get
  `Run test · Debug`; Run runs the project's
  `node_modules/.bin/vitest run <file> -t <name>` (or the package manager's
  exec) in a trusted folder; Runs records pass or fail and the count.
  **linux-ok**, on a lane host with Node.

### G3. A run that can't start doesn't say why (high)

- **What the user sees:** `Couldn't start Test: test_greeting` and
  `Couldn't start npm run test`. Runs says `Stopped without an exit code`,
  and its detail pane is empty. The cause (`Failed to spawn command 'python'
  / 'npm': No such file or directory`) is only in the app log.
- **Reproduce:** run any task or test whose program isn't on the PATH.
  `crates/fe-terminal-view/src/view.rs:465` logs the error and emits
  `Exited(None)`; `crates/fe-workbench/src/terminal_panel.rs:1113` toasts
  without it.
- **Proposed card:** *Say why a task or test couldn't start.* Scope:
  `fe-terminal-view` (carry the spawn error in the exit event),
  `fe-workbench` `terminal_panel.rs`, Runs, and l10n. Criteria: the toast and
  the Runs row name the program and the reason ("python wasn't found on your
  login shell's PATH"); the Runs detail shows the same line; a test spawns a
  missing program and asserts the text. **linux-ok.**

### G4a. A missing Python server is only a status item and a log line (high)

- **What the user sees:** a red status item, `pyrefly (.venv): stopped:
  pyrefly not found …`. The install command is only in a log tab the item
  opens, past the right edge. Nothing offers to install, and ty and pyright,
  the alternatives, aren't mentioned.
- **Reproduce:** open a `.py` file in a project with no pyrefly. Message:
  `lsp-server-not-found-install` in `crates/fe-lsp/l10n/en-US/fe-lsp.ftl:62`.
- **Proposed card:** *A missing language server gets a notice with one
  action.* Scope: the workbench's handling of a server that isn't found (a
  notice beside the status item), and l10n. Criteria: the first file opened
  for a language whose server isn't found shows one notice naming the server
  and its alternatives; its button runs the install command in a terminal
  (or copies it); once the server is installed, it starts with no restart; a
  test with a missing fake server asserts the notice and the button.
  Applies to every server with an `install` hint. **linux-ok.**

### G4b. The Python install command is pip, which a uv `.venv` doesn't have (high)

- **What the user sees:** `install it with pip install pyrefly`, in a uv
  project whose `.venv` has no pip (`uv add --dev pyrefly` or
  `uv tool install pyrefly` would work).
- **Reproduce:** the same open, in a project with `uv.lock` or `[tool.uv]`.
  Hint: `install: Some("pip install pyrefly")` in `crates/fe-lsp/src/registry.rs`.
- **Proposed card:** *Python server install hints suit the project.* Scope:
  `crates/fe-lsp/src/registry.rs` (the Python specs' `install`) and the code
  that formats the hint. Criteria: with `uv.lock` or `[tool.uv]` the hint is
  `uv add --dev <server>`; in a venv with pip it's `pip install <server>`;
  with neither it's `uv tool install <server>`; the same for ty, pyright and
  ruff; a test per case. **linux-ok.**

### G5a. The TypeScript servers have no install hint (high)

- **What the user sees:** `typescript-go: stopped: typescript-go not found`,
  in red, with nothing about how to get it. The log tab says only
  `typescript-go has written no output.`
- **Reproduce:** open any `.ts` file with no `tsc` on the PATH. The
  `typescript-go` and `typescript-language-server` specs in
  `crates/fe-lsp/src/registry.rs` have no `install`.
- **Proposed card:** *The TypeScript servers carry install hints.* Scope:
  `crates/fe-lsp/src/registry.rs` and its tests. Criteria: both TS specs have
  an `install` (for typescript-go, a TypeScript package whose `tsc` takes
  `--lsp`; for typescript-language-server,
  `npm i -g typescript-language-server typescript`), shown as G4a shows
  hints; a test asserts the not-found message names the command.
  **linux-ok.**

### G5b. `node_modules/.bin` isn't searched for the TypeScript server (high)

- **What the user sees:** a project that has its own server in
  `node_modules/.bin` still gets `not found`, even in a trusted folder.
- **Reproduce:** a trusted Vite project with the server installed locally
  and none on the PATH. `crates/fe-lsp/src/launcher.rs:786` skips relative
  and `node_modules/.bin` entries, though a trusted `.venv/bin` is searched
  for Python servers.
- **Proposed card:** *A trusted folder's `node_modules/.bin` is searched for
  servers.* Scope: the launcher's lookup in `crates/fe-lsp/src/launcher.rs`
  and its tests. Criteria: in a trusted folder,
  `<root>/node_modules/.bin/<command>` is found before the PATH; in an
  untrusted folder it isn't used; a test for each. **linux-ok.**

### G5c. The default TypeScript server needs a `tsc` that a Vite project doesn't have (high)

- **What the user sees:** nothing yet, because Node is absent here. The
  default spec runs `tsc --lsp --stdio`, but a Vite template pins
  `typescript ~5.9`, whose `tsc` has no `--lsp`, so once `node_modules` is
  installed (and G5b searches it), the server would fail to start.
- **Reproduce:** the Node pass ([Not covered](#not-covered)):
  `npm create vite@latest -- --template vanilla-ts`, `npm i`, open a `.ts`
  file.
- **Proposed card:** *Fall back when `tsc` has no `--lsp`.* Scope: the TS
  specs in `crates/fe-lsp/src/registry.rs` and the launcher's failure path.
  Criteria: when the `tsc` found doesn't support `--lsp`, Tenmoku starts
  typescript-language-server if it's found, or says that this `tsc` is too
  old and how to get one that works; a test with a fake `tsc` that rejects
  `--lsp`. **linux-ok**, on a lane host with Node; verify on the Mac too.

### G6a. Toasts and notifications cut off their detail (high)

- **What the user sees:** `lldb-dap isn't installed: lldb-dap wasn't found
  on your login`, cut off in the toast and shorter still in the
  notification centre. The rest of the advice (install LLVM, or set
  `debug.adapters.lldb-dap.command`) can't be read anywhere.
- **Reproduce:** Debug a Rust test on a host without lldb-dap or codelldb.
  The toast renders from `crates/fe-workbench/src/toast.rs`; the hint is in
  `crates/fe-dap/l10n/en-US/debug.ftl:51`.
- **Proposed card:** *Toasts and the notification centre show their whole
  detail.* Scope: `crates/fe-workbench/src/toast.rs` and the notification
  centre. Criteria: a long detail wraps to a few lines, with the rest one
  click away; the whole `dap-hint-*` text can be read; a test shows a long
  detail wraps instead of being cut. **linux-ok**; check the look on the
  Mac.

### G6b. A missing debug adapter's toast has no action (medium)

- **What the user sees:** the same toast with no button: no way to open the
  setting it names or copy an install command.
- **Reproduce:** as G6a.
- **Proposed card:** *A missing adapter's toast offers its fix.* Scope:
  fe-workbench `debug_session` and l10n. Criteria: the toast has "Open
  Settings" (at `debug.adapters.<id>.command`) and, where the hint has one,
  "Copy install command"; a test asserts both actions on a missing
  lldb-dap. **linux-ok.**

### G7a. A debug adapter that exits says nothing about why (high)

- **What the user sees:** `The debug adapter debugpy exited`. The Debug
  Console only says `Start a session to evaluate expressions.`.
- **Reproduce:** Debug a pytest test in a `.venv` without debugpy. The
  adapter is `<.venv python> -m debugpy.adapter`; it exits 1 with "No module
  named debugpy" on stderr, which isn't shown
  (`crates/fe-workbench/src/debug_session.rs:1705`).
- **Proposed card:** *An adapter that exits at start shows its stderr.*
  Scope: the fe-dap session (keep the adapter's stderr tail),
  `debug_session.rs`, and l10n. Criteria: the toast or Debug Console shows
  the adapter's last stderr lines; a test with a fake adapter that writes to
  stderr and exits 1 asserts them. **linux-ok.**

### G7b. A missing debugpy isn't caught before launch (medium)

- **What the user sees:** the adapter starts and exits, instead of a hint
  that debugpy is missing. The `dap-hint-debugpy` hint is never shown,
  because a Python *was* found.
- **Reproduce:** as G7a.
- **Proposed card:** *Check for debugpy before launching it.* Scope: the
  debugpy adapter's resolution in `crates/fe-dap/src/registry` and l10n.
  Criteria: before launch, Tenmoku checks that the interpreter can
  `import debugpy`; if not, it shows the hint with a command that suits the
  project (`uv add --dev debugpy` with uv, else `pip install debugpy`); a
  test with a venv lacking debugpy. **linux-ok.**

### G8. The trust prompt and the setup wizard open together, and keys go to the wizard (medium)

- **What the user sees:** on the first launch on a folder, the wizard with the
  trust prompt drawn over it. Enter moves the hidden wizard on a page
  instead of answering the prompt.
- **Reproduce:** fresh profile, launch on a folder (timeline rows 2 and 3).
  `crates/fe-workbench/src/setup_wizard.rs`, `crates/fe-workbench/src/trust.rs`.
- **Proposed card:** *One first-launch modal at a time.* Scope: fe-workbench
  setup wizard and trust. Criteria: the trust question comes after the
  wizard ends, or the wizard waits for it; keys go to the topmost modal; a
  test with a fresh profile and a folder presses Enter and asserts the
  folder is trusted. **linux-ok** (the in-window prompt); on the Mac, check
  whether the prompt is an NSAlert sheet and whether the same keys reach
  the wizard.

### G9a. Command palette ranks scattered matches above exact words (medium)

- **What the user sees:** `runs` → Configure User Snippets first; `blame` →
  Debug: Select Callee Frame first; `run task`, and even the exact title
  `Tasks: Run Task`, → Run Task… third, so Enter runs Rerun Last Task.
- **Reproduce:** Ctrl+Shift+P and type those words.
- **Proposed card:** *The palette ranks whole-word and prefix matches
  first.* Scope: the command palette's scorer (the picker in
  `kiln/crates/kiln-shell/src/picker.rs`, or wherever the palette scores
  rows). Criteria: for each of the four queries above, the command whose
  words match comes first, in a test. **linux-ok.**

### G9b. There's no palette command to show Runs (low)

- **What the user sees:** no `Runs: Show` (or `View: Runs`) among the
  `Runs:` commands; Runs opens only from the rail.
- **Reproduce:** Ctrl+Shift+P, type `runs`.
- **Proposed card:** *Runs can be opened from the palette.* Scope: the
  Runs panel's commands in fe-workbench and l10n. Criteria: `Runs: Show
  Runs` is in the palette and opens the panel; a test runs the command.
  **linux-ok.**

### G10. Problems says "No problems" when nothing is checking (medium)

- **What the user sees:** a tick and `No problems` for a Python project
  whose server never started, and for a TypeScript file with a saved syntax
  error (`let counter = 0: string`) that nothing checks.
- **Reproduce:** the Python pass, or the second TypeScript pass, then
  Ctrl+Shift+M (`crates/fe-workbench/src/problems_panel.rs:1037`).
- **Proposed card:** *Problems' empty state names languages with no
  server.* Scope: `problems_panel.rs` and l10n. Criteria: with an open file
  whose server is stopped or missing, the empty state says "pyrefly isn't
  running, so Python files aren't checked", with the same action as G4a.
  **linux-ok.**

### G11a. Debug Test builds before finding out there's no debugger (medium)

- **What the user sees:** a cargo build runs, and only after it does the
  adapter error come.
- **Reproduce:** Debug a Rust test without lldb-dap or codelldb
  (`crates/fe-workbench/src/debug_test.rs`, `build_argv`).
- **Proposed card:** *Debug Test checks the adapter first.* Scope:
  `debug_test.rs`. Criteria: with no adapter, the error comes before any
  build starts; a test asserts no build is spawned. **linux-ok.**

### G11b. Debug Test's build shows cargo's raw JSON (medium)

- **What the user sees:** a terminal tab of JSON from `cargo test --no-run
  --message-format=json-render-diagnostics`.
- **Reproduce:** as G11a, or with an adapter present.
- **Proposed card:** *Debug Test's build shows readable output.* Scope:
  `debug_test.rs` and the build's terminal tab. Criteria: the tab shows
  cargo's rendered messages (the JSON is read but not printed) or a progress
  line; a test asserts no JSON line reaches the tab. **linux-ok.**

### G11c. Debug Test opens a second row of tabs (low)

- **What the user sees:** the build's tab opens a second tab row under the
  first in the terminal panel.
- **Reproduce:** as G11a.
- **Proposed card:** *Debug Test's build tab joins the existing tab row.*
  Scope: the terminal panel's task tabs. Criteria: Debug Test opens no extra
  tab row; a test counts the rows. **linux-ok.**

### G12. No way forward from "No launch configurations" (medium)

- **What the user sees:** F5 shows one row that looks selected, and Enter
  does nothing.
- **Reproduce:** F5 in a project with no `.tenmoku/launch.toml`
  (`crates/fe-workbench/src/debug_session/picker.rs:120`).
- **Proposed card:** *F5 with no configurations offers to create one.*
  Scope: the debug picker and `launch_defs/detect.rs`. Criteria: the row
  says "Create .tenmoku/launch.toml"; Enter writes a configuration detected
  for the project (a cargo binary, `main.py`, or an npm script once
  JavaScript debugging exists) and opens it; a test covers it. The
  JavaScript adapter itself stays the D23 card. **linux-ok.**

### G13a. The setup wizard doesn't check language tools (medium)

- **What the user sees:** Appearance, Font, Keyboard, Editing and Ready, but
  nothing about the languages this folder needs.
- **Reproduce:** a fresh profile, launched on a folder.
- **Proposed card:** *A Languages step in the setup wizard.* Scope:
  `crates/fe-workbench/src/setup_wizard.rs` and l10n. Criteria: when a
  folder is open, a step lists the languages found in it, with each one's
  server, test runner and debugger shown as found, or missing with its
  install command (sharing G4b's hints); one click per tool runs the
  command; a test with a folder of `.py` files and no server. **linux-ok**
  for behaviour; **Mac** for the look.

### G13b. The wizard's Keyboard page is two buttons on an empty page (low)

- **What the user sees:** a page that is mostly empty space.
- **Reproduce:** a fresh profile, Continue to the Keyboard page.
- **Proposed card:** *The Keyboard page shows what it sets.* Scope:
  `setup_wizard.rs`. Criteria: the page previews a few keys for each choice
  (or the page is merged into Editing); a test asserts the preview.
  **linux-ok** for behaviour; **Mac** for the look.

### G14. Server features with no server: silence, a modal, or a toast (medium)

- **What the user sees:** in a TypeScript file with no server, hover shows
  nothing at all; rename opens a centred modal, `No language server for this
  file`, with an OK button. Neither names the server or says it's missing.
- **Reproduce:** the second TypeScript pass: Ctrl+K Ctrl+I, then F2, on
  `setupCounter`. Rename says it through `Workbench::say`
  (`crates/fe-workbench/src/lsp_rename.rs:89`); the call hierarchy says the
  same string as a toast (`hierarchy_panel.rs:880`); hover has no message.
- **Proposed card:** *A server feature with no server says why, the same way
  everywhere.* Scope: fe-workbench `lsp_rename.rs`, `hierarchy_panel.rs`, the
  hover path, and `workbench-lsp-no-server` in `lsp.ftl:92`. Criteria: hover,
  rename and call hierarchy with a stopped or missing server each show the
  same non-modal message naming the server and its state ("typescript-go
  isn't installed"), with G4a's install action; no modal; a test triggers each
  of the three with no server and asserts the message. **linux-ok.**

### G15. Long language-server status items overflow the status bar (low)

- **What the user sees:** the red pyrefly item running to the window's edge,
  pushing out Ln/Col, encoding and language.
- **Reproduce:** the Python pass (`workbench-lsp-status-stopped-error`,
  `crates/fe-workbench/l10n/en-US/lsp.ftl:136`).
- **Proposed card:** *Status items have a maximum width with an ellipsis.*
  Scope: the workbench status bar's LSP item. Criteria: the item is capped
  (say 40% of the bar) with an ellipsis and the full text in its tooltip;
  the right-hand items always show. **linux-ok.**

### G16. `rust-analyzer: indexing Indexing` (low)

- **What the user sees:** the status bar repeats the word while
  rust-analyzer indexes.
- **Reproduce:** the Rust pass, the first seconds after opening `lib.rs`.
  `workbench-lsp-status-indexing` (`lsp.ftl:133`) adds `indexing` before the
  server's own progress title, which is `Indexing`.
- **Proposed card:** *The server progress item doesn't repeat the server's
  title.* Scope: the workbench's LSP status item and `lsp.ftl`. Criteria:
  with a progress title of `Indexing`, the item reads
  `rust-analyzer: Indexing 4/22`; a title that isn't a state word keeps the
  prefix; a test covers both. **linux-ok.**

### G17. `by language server` and `by search` alone in the status bar (low)

- **What the user sees:** after F12, the status bar's left end reads only
  `by language server` (Rust) or `by search` (TypeScript, no server): a
  fragment with no subject.
- **Reproduce:** F12 on any symbol (`workbench-navigation-source`,
  `crates/fe-workbench/l10n/en-US/navigation.ftl:15`).
- **Proposed card:** *The navigation source reads as a sentence.* Scope:
  `navigation.ftl` and its call site in fe-workbench. Criteria: the item reads
  `Definition found by search` (or by the language server), or is left out
  when the server answered; a test asserts the text after a server answer
  and after a search fallback. **linux-ok.**

### G18a. Server log tabs have an `untitled` breadcrumb (low)

- **What the user sees:** the `pyrefly Log` and `typescript-go Log` tabs
  show `untitled` as their breadcrumb.
- **Reproduce:** click the red server item in the Python or TypeScript pass.
- **Proposed card:** *A server log tab's breadcrumb is its name.* Scope: the
  workbench's server-log buffer and the breadcrumb. Criteria: the breadcrumb
  shows `pyrefly Log`, not `untitled`; a test opens a server log and asserts
  it. **linux-ok.**

### G18b. Server log lines don't wrap (low)

- **What the user sees:** long log lines, including the only install hint,
  run past the right edge.
- **Reproduce:** as G18a, in the Python pass.
- **Proposed card:** *Server logs soft-wrap.* Scope: the server-log buffer's
  view settings. Criteria: a server log tab soft-wraps whatever the editor's
  wrap setting; a test asserts a long line wraps. **linux-ok.**

### G19a. A Runs row gives no test count (low)

- **What the user sees:** `✓ Test: area_multiplies_the_sides — Exited with
  code 0`: the row doesn't say how many tests passed.
- **Reproduce:** Run test on a Rust test, then open Runs
  (`workbench-runs-summary-exit`, `crates/fe-workbench/l10n/en-US/runs.ftl:50`).
- **Proposed card:** *A test run's Runs row says what passed.* Scope:
  `runs.rs`, `runs_panel.rs` and `runs.ftl`. Criteria: a test run's row reads
  `1 passed` (or `1 failed`) from the runner's summary line where there is
  one, else the exit code; a test runs a cargo test and asserts the row.
  **linux-ok.**

### G19b. A Runs row's age reads as a duration (low)

- **What the user sees:** `29s` at the row's end, which is how long ago the
  run was, not how long it took, and nothing says which.
- **Reproduce:** as G19a, open Runs a while after the run (`runs_panel.rs`).
- **Proposed card:** *Runs labels when a run happened.* Scope:
  `runs_panel.rs` and `runs.ftl`. Criteria: the time column reads
  `29 s ago`; a duration, if shown, is labelled (`took 1.8 s`); a test
  asserts the text. **linux-ok.**

### G20. Completion rows show their detail twice (low)

- **What the user sees:** `is_square()  fn(&self) -> bool fn(&self) -> bool
  method`, and `i32 i32` on other rows.
- **Reproduce:** the Rust pass, `rect.is` in `app/src/main.rs`. The row draws
  `labelDetails` (`crates/fe-workbench/src/lsp.rs:3434`) and `detail` side by
  side, and rust-analyzer fills both with the signature.
- **Proposed card:** *A completion row draws each detail once.* Scope: the
  completion row's text in `crates/fe-workbench/src/lsp.rs` and
  `crates/fe-gpui/src/completion_menu.rs`. Criteria: when `labelDetails.detail` or
  `labelDetails.description` equals `detail`, it's drawn once; a test with an
  item shaped like rust-analyzer's asserts the row's text. **linux-ok.**

### G21. Run Task rows repeat their command (low)

- **What the user sees:** `npm run test   npm · npm run test`: the label, then
  the same command again in the detail.
- **Reproduce:** Run Task… in the TypeScript project.
- **Proposed card:** *Task rows don't repeat the label in the detail.* Scope:
  the task picker's npm (and other detected) task rows in fe-workbench.
  Criteria: an npm script row reads `test` with the detail `npm · vitest`
  (the script's body); no row's detail repeats its label; a test asserts a
  `package.json` script's row. **linux-ok.**

### G22. The open folder is listed under Recent Folders (low)

- **What the user sees:** the Start page in `pyproj` lists `pyproj` itself
  under Recent Folders.
- **Reproduce:** the Python pass, Skip setup on a fresh profile
  (`crates/fe-workbench/src/start_page_model.rs`).
- **Proposed card:** *Recent Folders leaves out the folder this window has
  open.* Scope: `start_page_model.rs` and its tests. Criteria: the window's
  own root isn't listed; other recent folders still are; a test in
  `start_page_tests.rs` covers it. **linux-ok.**

### G23. The pinned hover's marker is an emoji that may not render (low)

- **What the user sees:** a box glyph where the pin marker should be, on a
  host with no emoji font.
- **Reproduce:** pin a hover card (Rust pass): `gpui-hover-pinned = 📌`
  (`crates/fe-gpui/l10n/en-US/hover.ftl:13`).
- **Proposed card:** *The pinned hover marker is an icon.* Scope: the fe-gpui
  hover footer and `hover.ftl`. Criteria: the marker is drawn with the kiln
  icon set's pin, not text; no `.ftl` string holds an emoji used as an icon;
  a test asserts the footer draws the icon. **linux-ok**; the look on the
  **Mac**.

### G24. A related note is listed as its own problem, ahead of its error (low)

- **What the user sees:** in Problems, rustc's `expected due to this` comes
  first as a top-level row, before the `mismatched types` error it belongs
  to, and it shows again as that error's child. The info counter counts it.
- **Reproduce:** the Rust pass: a type error in `main.rs`, saved
  (`crates/fe-workbench/src/problems_panel.rs`).
- **Proposed card:** *Problems shows related information only under its
  diagnostic.* Scope: `problems_panel.rs` and the diagnostics merge for
  rustc's flycheck. Criteria: a hint that is the related information of
  another diagnostic appears only as its child, and isn't counted; a test
  with a rustc-shaped pair asserts one top-level row. **linux-ok.**

### G25. Buffer words mixed into member completion (low)

- **What the user sees:** after `rect.`, two `Word in lib.rs` rows under the
  server's methods.
- **Reproduce:** the Rust pass, `rect.is`.
- **Proposed card:** *Member completion leaves out buffer words when the
  server answered.* Scope: the completion merger in fe-workbench. Criteria:
  after a `.` with a server answer, no word rows; with no server, word rows
  still come (they are the TypeScript pass's only completion); a test covers
  both. **linux-ok.**

### G26. Blame in a side-by-side diff clips the right pane (low)

- **What the user sees:** toggling blame in the side-by-side diff puts the
  blame column between the two panes, and the right pane's text is cut off.
- **Reproduce:** the Python pass: open `__init__.py`'s diff from Changes,
  then Git: Toggle Blame Annotations (`crates/fe-workbench/src/git_blame_column.rs`).
- **Proposed card:** *Blame in a side-by-side diff fits.* Scope:
  `git_blame_column.rs` and the diff view's layout. Criteria: in a
  side-by-side diff, blame is drawn on one pane only (the new side), and at
  a 1200 px window both panes' text area keeps its width; a layout test
  asserts it. **linux-ok**; the look on the **Mac**.

### G27. Uncommitted lines get an empty blame column (low)

- **What the user sees:** blame annotations on committed lines, and nothing
  beside the lines not yet committed.
- **Reproduce:** the Rust pass: Git: Toggle Blame Annotations in a file with
  an uncommitted edit (`git_blame_column.rs`).
- **Proposed card:** *Blame labels uncommitted lines.* Scope:
  `git_blame_column.rs`, `git_blame.rs` and l10n. Criteria: an uncommitted
  line shows `Not committed yet`, dimmed; a test in
  `git_blame_column_tests.rs` asserts it. **linux-ok.**

## What worked

- Highlighting was immediate in all three languages, with no grammar
  download or prompt.
- rust-analyzer was found through rustup and was ready within 5 s. Hover
  (with a caller count), go to definition, rename, inlay hints and
  diagnostics from both rustc and rust-analyzer all worked.
- Rust's Run Test passed from the lens in under 2 s, and Runs recorded it.
- The `.venv` was detected for the Python server (`pyrefly (.venv)`). Run
  Task found the npm scripts.
- Without a server, go to definition still found a Python or TypeScript
  definition (by search), and word completion worked.
- Rust's environment needed nothing: rust-analyzer and `cargo` ran the
  toolchain the project's `rust-toolchain.toml` pins.
- Git: tree badges, gutter marks, the Changes panel, the side-by-side diff
  and blame worked in every project.
- The theme and file icons were right for every file shown.

## Not covered

- **A pass with Node and uv installed.** Downloading them was refused in this
  lane, so neither the TypeScript server, Vitest, a `uv sync` `.venv`, pytest
  nor debugpy was ever present. The next pass should install uv, Node (with
  `npm create vite@latest -- --template vanilla-ts` and `npm i -D vitest`),
  pyrefly and debugpy, and rerun steps 2 to 6. It can run on the Mac or on a
  Linux lane allowed to install them. G2, G5b and G5c need it to be checked once
  built.
- **The Run (binary) path** for `app`: there's no `▷ Run` lens on `fn main`,
  and it wasn't tried through Run Task.

## For the Mac pass

A short pass with the real-app probe recipe (`TENMOKU_NO_IPC=1`, a fresh
copied state dir) on the same three projects:

1. **Rendering judgements**: the setup wizard (especially the empty
   Keyboard page), Start page, status bar, toasts, the notification centre,
   the hover card and its 📌 marker (Apple Color Emoji), Problems' empty
   state, and the Runs list. Is anything unstyled or unfinished at 2×?
2. **NSAlert prompts**: is the trust prompt a native sheet on macOS, and does
   it still open over the wizard? Do Return and Escape reach it, or the
   wizard (G8)?
3. **codelldb and lldb-dap on macOS**: with Xcode's command-line tools,
   `xcrun lldb-dap` should be found. Does Debug Test on a Rust test stop at a
   breakpoint? Without Xcode, what does the toast say, and can it be read
   (G6a)?
4. **Python on macOS**: confirm G1. There's no `python` without a venv on the
   PATH, so the lens's `python -m pytest` fails in a uv project.
5. **Login-shell PATH from Finder**: when the app is launched from the Dock
   (not a terminal), are rustup's `rust-analyzer`, Homebrew's
   `/opt/homebrew/bin`, and `~/.local/bin` (uv tools) found?
6. **Metal**: the GPU paths that Linux's software Vulkan doesn't exercise:
   scrolling the diff, the minimap and the blame column.
7. **The Node and uv pass** above, if it isn't run on Linux first.
