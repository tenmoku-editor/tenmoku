---
task_uid: "01m8fnd55692a2pm0gv784tycy"
task: "T421"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "`tests::registry::lean::lean_gets_lake_serve_by_default` and `tests::registry::lean::lean_language_id_passes_through_and_the_fake_server_gets_didopen` pass"
    required: true
    manual: false
  - id: "C2"
    text: "`tests::registry::lean::settings_can_disable_or_override_lean` and `tests::registry::lean::server_root_is_the_nearest_lean_toolchain` pass"
    required: true
    manual: false
  - id: "C3"
    text: "`tests::registry::lean::file_progress_is_logged_once_and_diagnostics_still_arrive` passes, and `tests::router::unknown_notifications_do_not_stop_the_loop` passes unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "README.md, the [lsp.servers] doc text (settings.rs, settings.schema.json, settings.ftl), the regenerated docs/user/src/reference/settings.md and BUILT_IN_SERVERS name lean; the decision file records lake serve and its lean --server fallback, the marker order and why, the elan install line, and the four known limits (window root wins, dependency builds on open, initialize timeout, no goal view)"
    required: true
    manual: false
---

# Make the Lean 4 server (lake serve) a built-in language server for .lean files, rooted at the nearest lean-toolchain (Mac T2187)

# Make the Lean 4 server (lake serve) a built-in language server for .lean files, rooted at the nearest lean-toolchain

User request (2026-11-27): Lean 4 language server support. Lean 4 syntax already ships as a first-party WebAssembly grammar
(T2146, extensions/grammars/lean, language `lean`, `.lean`); no server runs for it today.

Add a `lean` spec to `builtin_specs` in crates/fe-lsp/src/registry.rs, the way gopls, jdtls and csharp-ls are
(docs/decisions/2pj9dv7s78-csharp-server.md is the closest precedent: an extension grammar's language with a built-in spec).
The generic path already covers Lean's standard LSP features; this card is a table row, the server-name lists that must stay
in step, docs, and one small router change so Lean's `$/lean/fileProgress` stream doesn't flood the log. Nothing is shipped
or installed by Tenmoku, so THIRD_PARTY.md and NOTICE do not change.

## Server facts (checked 2026-11-27 against leanprover/lean4 v4.36.0 source)

- **Command.** `lake serve` (src/lake/Lake/CLI/Serve.lean). It loads the Lake workspace in its working directory, then execs
  `lean --server` with the workspace's environment (LEAN_PATH etc.). If the workspace can't be loaded, including no
  lakefile at all, it prints `warning: package configuration has errors, falling back to plain \`lean --server\`` on stderr
  and runs plain `lean --server`, and `lake setup-file` then treats each file as standalone. So one command serves both a
  Lake project and a loose `.lean` file: no `lean --server` spec and no command switching by marker.
- **Toolchains.** `lake` and `lean` on the PATH are normally elan's proxies (`~/.elan/bin`), which pick the toolchain from
  the nearest `lean-toolchain` above the working directory. fe-lsp's launcher runs the server with `current_dir(root)`
  (launcher.rs ~518) and resolves bare commands on the login shell's PATH, which is where elan-init puts `~/.elan/bin`.
  Install: `curl https://elan.lean-lang.org/elan-init.sh -sSf | sh` (elan's README; Windows uses `elan-init.ps1`).
- **Language id.** The grammar's language is `lean`; `document::language_id` passes it through (no table change). The
  watchdog doesn't check the client's languageId (it re-sends `lean` to its file workers itself).
- **Capabilities** (src/Lean/Server/Watchdog.lean `mkLeanServerCapabilities`): incremental sync with save (includeText),
  completion (resolve, trigger `.`), hover, declaration, definition, typeDefinition, references, call hierarchy, rename
  with prepare, workspace symbols, document highlight, document symbols, folding ranges, semantic tokens (full and range,
  standard legend), code actions (resolve; quickfix, refactor, source.organizeImports), inlay hints, signature help
  (trigger space), colorProvider. All go through fe-lsp's existing generic features; none needs a Lean-specific path.
- **Dynamic registration.** After `initialized` it registers `workspace/didChangeWatchedFiles` for `**/*.lean` and
  `**/*.ilean` (registration.rs handles it, root-scoped as for every server).
- **Readiness.** Lean sends no `$/progress` and no `experimental/serverStatus`; the default `progress` mode makes it
  Ready ~500 ms after `initialize` answers, and in that mode an empty answer is never final, which is right for a server
  that answers from whatever has been elaborated so far. Keep the default (no `readiness` field).
- **Lean-specific notifications** the client receives: `$/lean/fileProgress`
  (`{ textDocument: {uri, version}, processing: [{range, kind: 1|2}] }`, sent as each command is elaborated, an empty
  `processing` when the file is done) and diagnostics pushed incrementally as elaboration proceeds (each push the full set
  so far). router.rs already ignores unknown notifications without stopping the loop
  (`tests::router::unknown_notifications_do_not_stop_the_loop`), but logs each one at info: one line per fileProgress,
  hundreds per edit of a long file. See change 2.
- **Elaboration time.** Requests at a position wait until the server has elaborated that far, so on a first open hover,
  completion and definition can exceed their timeouts (hover 3 s, `lsp.timeouts.*`) and show nothing until elaboration
  catches up. That's the right behaviour (§3.5: a timeout is no answer); document it, change nothing.

## Changes

1. registry.rs: after csharp-ls, `ServerSpec { root_markers: ["lean-toolchain", "lakefile.lean", "lakefile.toml"],
   install: Some("curl https://elan.lean-lang.org/elan-init.sh -sSf | sh"), ..spec("lean", "lake", &["serve"], &["lean"]) }`
   with a comment giving the facts above in two or three lines. `lean-toolchain` comes first because every Lake package
   has one at its root and elan picks the toolchain from the nearest one, so the server and its toolchain root at the same
   folder; with the lakefiles first, a package with `lakefile.toml` under a parent with `lakefile.lean` would root at the
   parent (first marker found anywhere up wins, registry.rs `server_root`).
2. router.rs `ClientState::notified`, the `_` arm: an ignored notification whose method starts with `$/` (the LSP spec says
   a client may ignore those) is logged at info once per session per method, with "(further ones aren't logged)" appended,
   and not again; other ignored methods keep logging every time, as today. A small per-session set of methods; no other
   change to the router. `$/progress` and the handled methods are unaffected.
3. Server-name lists that must stay in step (as T1770 did for csharp-ls): `BUILT_IN_SERVERS` in
   crates/fe-workbench/src/plugin_prompt.rs (12 -> 13) and its pin in plugin_prompt_tests.rs; the built-in table and the
   default `specs()` name list in `tests::registry::builtin_specs` (crates/fe-lsp/src/tests/registry.rs, ~line 106-245); the `[lsp.servers]` doc text in
   crates/fe-config/src/settings.rs (~1667), crates/fe-config/settings.schema.json (~1226) and
   crates/fe-config/l10n/en-US/settings.ftl (~551); then regenerate docs/user/src/reference/settings.md with
   `cargo run -p fastedit --example gen_user_docs` (crates/fastedit/tests/user_docs_fresh.rs fails otherwise).
4. README.md "Language servers" bullet (~line 76): add the Lean server, the elan install line, and the known limits below
   in one sentence with a link to the decision file.
5. docs/decisions/<lane>-lean-server.md: the decision (built-in spec, not `[contributes.lsp.lean]` in the grammar
   extension: no consent prompt, same as csharp-ls and kotlin-lsp for extension grammars, and plugins can still reach it
   as `lsp:lean`), the facts above with the v4.36.0 source paths, the marker order and why, and the known limits.

## Known limits (docs and decision file; not fixed here)

- **Window root wins.** A file under the window's folder roots at that folder (`server_root`), whatever markers lie
  between. A Lake project in a subfolder of the opened folder therefore gets `lake serve` at the outer folder, which falls
  back to plain `lean --server`: the file's imports from its own package and its dependencies (Mathlib) don't resolve.
  Open the Lake project's folder itself. Letting markers beat the window root is a cross-server design change, not
  Lean's alone; name it as an open question in the decision file.
- **Dependency builds on open.** fe-lsp's `didOpen` carries no `dependencyBuildMode`, which Lean reads as `always`
  (Watchdog.lean, `p.dependencyBuildMode?.getD .always`): opening a file builds its out-of-date imports first. For a
  Mathlib project without its cache that is a long build; run `lake exe cache get` (Mathlib) or `lake build` first.
- **Initialize timeout.** fe-lsp waits 30 s for `initialize` (server.rs `INITIALIZE_TIMEOUT`). A first `lake serve` that
  makes elan download a toolchain, or Lake clone missing dependencies, can take longer and shows the initialize-timeout
  status; run `lake build` once in a terminal, then restart the server.
- **No goal view or infoview.** `$/lean/plainGoal` / `$/lean/plainTermGoal` and the RPC widget protocol are not used here
  (follow-up card: the goal view).

## Not-installed behaviour

No new string: a missing `lake` gives the existing `lsp-server-not-found-install` status ("lake not found; install it with
curl ...", crates/fe-lsp/l10n/en-US/fe-lsp.ftl:62), as pyrefly's does.

## Tests (new files only, plus the pinned lists above)

crates/fe-lsp/src/tests/registry/lean.rs, declared `mod lean;` in crates/fe-lsp/src/tests/registry.rs (pattern:
tests/registry/csharp.rs and gopls.rs):

- `tests::registry::lean::lean_gets_lake_serve_by_default`: `server_for(&specs, "lean")` is `lean`, command `lake`, args
  `["serve"]`, languages `["lean"]`, markers `lean-toolchain`, `lakefile.lean`, `lakefile.toml`, readiness `Progress`,
  install set; no other built-in claims `lean`.
- `tests::registry::lean::lean_language_id_passes_through_and_the_fake_server_gets_didopen`: `language_id("lean", a.lean)`
  is `lean`, and a routed fake server sees `languageId` `lean` (as the csharp test).
- `tests::registry::lean::settings_can_disable_or_override_lean`: `enabled = false` leaves `lean` with no server; a
  `command`/`args` override (`/opt/lean/bin/lean`, `["--server"]`) replaces both, markers kept.
- `tests::registry::lean::server_root_is_the_nearest_lean_toolchain`: in a temp dir with no window root, `outer/lakefile.lean`
  + `outer/lean-toolchain` and `outer/pkg/lakefile.toml` + `outer/pkg/lean-toolchain`: `outer/pkg/Pkg/A.lean` roots at
  `outer/pkg`; with `outer/pkg/lean-toolchain` removed it roots at `outer` (lean-toolchain beats a nearer lakefile.toml:
  document that this is the marker order's trade-off); a loose `loose/B.lean` with no markers roots at `loose`;
  window-root-wins is unchanged.
- `tests::registry::lean::file_progress_is_logged_once_and_diagnostics_still_arrive`: with logs captured for the session's
  thread, the fake server sends `$/lean/fileProgress` three times (the real shape above, the last with empty
  `processing`), then a versioned `publishDiagnostics`; the diagnostic reaches the manager, and exactly one captured line
  names `$/lean/fileProgress`. `tests::router::unknown_notifications_do_not_stop_the_loop` still passes unchanged.

No real-server test: Lean isn't on CI and no recent built-in server card added one (the `#[ignore]`d
crates/fe-lsp/tests/real_server.rs set is for the four original servers). A separate human check task covers the running
app.

## Notes for the lead

Linux-OK (label linux-ok): registry, router and strings, no GPUI, no OS cfg. Overlaps, all small: registry.rs and
tests/registry/** with T1742 (ready, but behind T1739's chain), the `mod` lines of tests/registry.rs with T2159, router.rs with
T2110 (ready) and T2109 (lent to neon). None needs a dependency; let the conflict check serialize.

Do not widen --scope; if a file outside it is needed, stop and say so.
