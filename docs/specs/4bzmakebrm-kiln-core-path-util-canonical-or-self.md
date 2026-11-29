---
task_uid: "01m8e8n0r8cp0j8n4bzmakebrm"
task: "T461"
rev: 1
type: "refactor"
complexity: "s"
criteria:
  - id: "C1"
    text: "`cargo nextest run -p kiln-core --test path_util` passes: `canonical_or_self_returns_the_path_when_it_is_missing`, `canonical_or_self_resolves_a_symlinked_ancestor` (Unix), `canonical_existing_prefix_keeps_the_missing_tail`, `canonical_existing_prefix_resolves_the_nearest_existing_ancestor`, `normalize_lexical_drops_dot_and_folds_dotdot`, `normalize_lexical_keeps_a_leading_dotdot_when_relative_and_drops_it_at_a_root`, `resolve_beneath_folds_dotdot_inside_the_root`, `resolve_beneath_refuses_a_path_that_leaves_the_root`, `resolve_beneath_refuses_an_absolute_path`"
    required: true
    manual: false
  - id: "C2"
    text: "The existing launch, task and coverage tests and the debug panel, hover and gutter tests in fe-workbench pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "No other copy remains in the six files: `rg -n 'fn resolve_cwd|fn canonical\\(|fn normalize\\(' crates/fe-workbench/src/launch_defs.rs crates/fe-workbench/src/task_defs.rs crates/fe-workbench/src/coverage.rs crates/fe-workbench/src/debug_hover.rs crates/fe-workbench/src/debug_gutter.rs crates/fe-workbench/src/agent_audit.rs` finds nothing"
    required: true
    manual: false
  - id: "C4"
    text: "`rg -n 'fn resolve_beneath|fn normalize_lexical|fn canonical_or_self' crates kiln/crates` finds each once, in `kiln/crates/kiln-core/src/path_util.rs`"
    required: true
    manual: false
---

# kiln_core::path_util: canonical_or_self, canonical_existing_prefix, normalize_lexical and resolve_beneath; the copies in six fe-workbench files use them (reuse audit 6)

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), § 6; the user approved acting on it. Every file:line below was re-checked on `main`.

# Path canonicalize-or-self and lexical normalisation

`kiln_core::platform::canonicalize` (`platform/fs.rs:215`) already returns the user-facing form of a canonical path (no `\\?\` on Windows). On top of it, fe-* crates each keep a private one-liner:
- canonicalize-or-self: `crates/fe-workbench/src/debug_hover.rs:101`, `debug_gutter.rs:652`, `agent_audit.rs:476` (all `dunce::canonicalize(p).unwrap_or_else(|_| p.to_owned())`); also `debug_session.rs:871`, `test_lens.rs:160` (`std::fs::canonicalize`) and 19 inline uses.
- Byte-identical `resolve_cwd(root, cwd)` in `launch_defs.rs:651` and `task_defs.rs:450` (a relative path under a root with `.`/`..` worked out, `None` if it leaves the root or is absolute).
- Lexical normalisation: `coverage.rs:1172 normalize` (drops `..` under a root, keeps a leading `..` when relative), `task_problems.rs:219` (pushes `..` at a root: differs), `fe-markdown/src/target.rs:189`, `fe-lsp/src/registry.rs:554`, `fe-config/src/editorconfig.rs:274` (follows symlinks before popping, deliberately).
The copies disagree on a missing file, which is how a root through `/var` vs `/private/var` bit once (`debug_breakpoints.rs` comment at :141): `disk_sync.rs:591` falls back to the canonical parent + file name; `fe-markdown/src/target.rs:163` walks up to the nearest existing ancestor.

## Files
- `kiln/crates/kiln-core/src/path_util.rs` (new; `paths.rs` is app directories, so a new module), `pub mod path_util` in `lib.rs`:
  - `canonical_or_self(path) -> PathBuf`: `platform::canonicalize` or the path as given.
  - `canonical_existing_prefix(path) -> PathBuf`: the nearest existing ancestor canonicalised, the missing tail re-appended.
  - `normalize_lexical(path) -> PathBuf`: coverage.rs's rule (nothing read from disk).
  - `resolve_beneath(root: &Path, rel: &str) -> Option<PathBuf>`: `resolve_cwd`'s rule.
- `launch_defs.rs`, `task_defs.rs` (`resolve_cwd` -> `resolve_beneath`), `coverage.rs` (`normalize` -> `normalize_lexical`; its `pub(crate)` use sites import the shared one), `debug_hover.rs`, `debug_gutter.rs`, `agent_audit.rs` (`canonical` -> `canonical_or_self`).
- Tests: `kiln/crates/kiln-core/tests/path_util.rs`.
- Not migrated, by design: `disk_sync.rs` (T2054), `debug_session.rs` (T2070), `test_lens.rs` (T2059), `task_problems.rs` (different `..`-at-root rule: reconcile separately), editorconfig (symlink-following on purpose), `fe-markdown`, `fe-lsp`, the 19 inline uses. `canonical_existing_prefix` is for those later migrations (disk_sync and markdown target are its first users); it lands here with its tests.
- On Windows `platform::canonicalize` keeps a UNC verbatim path verbatim where `dunce` strips it; note it, and that Windows CI covers it.

## Reuse
Extends kiln-core (`platform::canonicalize`) rather than a per-crate `canonical`. T2116 and T2117 hold `task_defs.rs`; this card waits for them.

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes` name the existing components you reused or extended, and record any copy you found but could not migrate with its file:line.

## Implementation notes

- Extended `kiln_core::platform::canonicalize` (new `kiln_core::path_util`); fe-workbench reaches it as `kiln::core::path_util`.
- `coverage.rs` re-exports `normalize_lexical as normalize` (`pub(crate)`) so `coverage_tests.rs`, outside scope, compiles unchanged.
- Not migrated (as specced): `task_problems.rs:219` `normalize` (different `..`-at-root rule), `disk_sync.rs`, `debug_session.rs`, `test_lens.rs`, editorconfig, fe-markdown, fe-lsp, the inline `dunce::canonicalize` uses in `coverage.rs` (e.g. :1023, :1066, :1293) and elsewhere.
- Windows: `platform::canonicalize` keeps a UNC verbatim path where `dunce` stripped it; Windows CI covers it.
