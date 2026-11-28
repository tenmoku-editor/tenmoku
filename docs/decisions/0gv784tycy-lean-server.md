# Lean 4 built-in language server (T421)

## Decision

- **Lean**: `lake serve` is the built-in server for the `lean` language
  (first-party grammar extensions/grammars/lean, `.lean`). The spec is a table
  row in `builtin_specs`, like gopls, jdtls and csharp-ls
  (docs/decisions/2pj9dv7s78-csharp-server.md): not `[contributes.lsp.lean]`
  in the grammar extension, so there is no consent prompt (same as csharp-ls
  and kotlin-lsp), and plugins can still reach it as `lsp:lean`.
- Nothing is shipped or installed, so THIRD_PARTY.md and NOTICE don't change.
- **Install**: elan, `curl https://elan.lean-lang.org/elan-init.sh -sSf | sh`
  (Windows: `elan-init.ps1`). It puts `~/.elan/bin` on the login shell's
  `PATH`, where fe-lsp resolves bare commands. A missing `lake` gives the
  existing `lsp-server-not-found-install` status, as pyrefly's does.

## Facts (leanprover/lean4 v4.36.0 source, checked 2026-11-27)

- **`lake serve`** (src/lake/Lake/CLI/Serve.lean) loads the Lake workspace in
  its working directory and execs `lean --server` with the workspace's
  environment (LEAN_PATH etc.). If the workspace can't be loaded, including no
  lakefile at all, it prints "warning: package configuration has errors,
  falling back to plain `lean --server`" on stderr and runs plain
  `lean --server`; `lake setup-file` then treats each file as standalone. One
  command therefore serves a Lake project and a loose `.lean` file: no
  `lean --server` spec, no command switching by marker. The fallback is
  also what a manual override can name: `command = "lean"`, `args = ["--server"]`.
- **Toolchains**: `lake` and `lean` are normally elan's proxies, which pick
  the toolchain from the nearest `lean-toolchain` above the working directory.
  The launcher runs the server with `current_dir(root)`.
- **Language id**: `lean` passes through unchanged.
- **Capabilities** (src/Lean/Server/Watchdog.lean `mkLeanServerCapabilities`):
  incremental sync, completion, hover, definition and friends, references,
  call hierarchy, rename, workspace and document symbols, semantic tokens,
  code actions, inlay hints, signature help. All go through the generic
  features; none needs a Lean-specific path.
- **Readiness**: Lean sends no `$/progress` or `experimental/serverStatus`;
  the default `progress` mode makes it Ready ~500 ms after `initialize`, and
  an empty answer is never final there, which suits a server that answers from
  whatever has been elaborated so far.
- **`$/lean/fileProgress`** is sent as each command is elaborated, hundreds of
  times per edit of a long file. The router already ignored unknown
  notifications at info; it now logs an ignored `$/` notification once per
  session per method ("further ones aren't logged"), since a client may
  ignore those. Other ignored methods log every time, as before.

## Root markers: `lean-toolchain`, `lakefile.lean`, `lakefile.toml`

`server_root` takes the first marker found anywhere above the file, so order
matters. Every Lake package has a `lean-toolchain` at its root and elan picks
the toolchain from the nearest one, so listing it first roots the server and
its toolchain at the same folder. With the lakefiles first, a package with
`lakefile.toml` under a parent with `lakefile.lean` would root at the parent.
The trade-off: a nearer lakefile without its own `lean-toolchain` loses to a
farther `lean-toolchain`, which is also where elan would look.

## Known limits (not fixed here)

- **Window root wins.** A file under the window's folder roots at that folder
  (`server_root`), whatever markers lie between. A Lake project in a subfolder
  of the opened folder gets `lake serve` at the outer folder, which falls back
  to plain `lean --server`: the file's imports from its own package and its
  dependencies (Mathlib) don't resolve. Open the Lake project's folder itself.
  Open question: letting markers beat the window root is a cross-server design
  change, not Lean's alone.
- **Dependency builds on open.** `didOpen` carries no `dependencyBuildMode`,
  which Lean reads as `always` (Watchdog.lean,
  `p.dependencyBuildMode?.getD .always`): opening a file builds its
  out-of-date imports first. For a Mathlib project without its cache that is a
  long build; run `lake exe cache get` (Mathlib) or `lake build` first.
- **Initialize timeout.** fe-lsp waits 30 s for `initialize` (server.rs
  `INITIALIZE_TIMEOUT`). A first `lake serve` that makes elan download a
  toolchain, or Lake clone missing dependencies, can take longer and shows the
  initialize-timeout status; run `lake build` once in a terminal, then restart
  the server.
- **No goal view or infoview.** `$/lean/plainGoal` / `$/lean/plainTermGoal`
  and the RPC widget protocol aren't used (follow-up card: the goal view).
- **Elaboration time.** Requests at a position wait until the server has
  elaborated that far, so on a first open hover, completion and definition can
  exceed their timeouts (`lsp.timeouts.*`) and show nothing until elaboration
  catches up. That is right (a timeout is no answer); nothing changes.
