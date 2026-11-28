---
task_uid: "01m8fe25cxep4rvg5bgn6fs68h"
task: "T2186"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/check-plugin-registry.sh runs scripts/build-plugin-registry.sh on every listed plugin under extensions/plugins against a stub index (real wasm32-wasip2 build, adding the target if missing) and fails naming the plugin when its build or manifest check fails"
    required: true
    manual: false
  - id: "C2"
    text: "It fails, naming the plugin, both versions and a changed file, when a listed plugin's directory changed since the base (--base, else REGATTA_BASE_SHA, else git merge-base HEAD main), not counting tests/**, registry.toml, .gitignore, build.* and the checked-in module, and extension.toml's version isn't higher by semver; a raised version, a new plugin or no base passes"
    required: true
    manual: false
  - id: "C3"
    text: "scripts/test-check-plugin-registry.sh (new; temp git repo, --dry-run builds, no cargo) covers: unraised src change, lowered version and refused manifest fail; raised version, tests-only change, module-only change, new plugin and no base pass; and it passes"
    required: true
    manual: false
  - id: "C4"
    text: "regatta.toml has a plugins command and gate stage running the check, when paths extensions/plugins/**, kiln/crates/kiln-plugin/wit/**, crates/fe-plugin/wit/**, rust-toolchain.toml, scripts/build-plugin-registry.sh and scripts/check-plugin-registry.sh, listed in pipeline.gate"
    required: true
    manual: false
  - id: "C5"
    text: "scripts/publish-grammar-registry.sh prints a ::warning annotation naming the id, version and both digests when the published index lists the same plugin id and version with another sha256, and still publishes; scripts/test-publish-grammar-registry.sh covers it and passes"
    required: true
    manual: false
  - id: "C6"
    text: "docs/release/plugin-registry.md, 'Releasing a new version', describes the gate check and the same-version warning"
    required: true
    manual: false
---

# Gate check: a listed plugin must build for wasm and raise its version when its published files change, and the publish warns on a same-version rebuild, so one plugin can't block the grammar publish after merge

# Catch a broken or unversioned plugin change before it merges, not in the registry publish

Follow-up of T2170 (CI publishes first-party plugins to the live registry). Read T2170's spec
(`docs/specs/xw08bdvenc-ci-publishes-first-party-plugins-to-the.md`, "Implementation notes"),
`scripts/publish-grammar-registry.sh`, `scripts/build-plugin-registry.sh` and
`docs/release/plugin-registry.md` ("An archive's release and URL", "Releasing a new version") first.

## What is and isn't broken

- **"Bytes changed, version not raised" no longer fails the publish.** T2170's final head (4af221a6c)
  tags a plugin's release `<id>-<first 16 hex of the archive's SHA-256>`, so new bytes under an old version
  are a new release and the run goes on. Don't add a skip for it. What's left of that case is silent: users
  holding that version are never told it changed, and nothing tells the author to raise it.
- **A plugin that doesn't build still blocks every grammar.** `grammars.yml`'s build job runs
  `scripts/build-plugin-registry.sh`, which dies on the first plugin whose manifest check or
  `cargo build --release --locked --target wasm32-wasip2` fails. The job fails, so no grammar or plugin
  publishes. Nothing before merge builds a plugin for wasm: plugins aren't workspace members, `ci.yml` and the
  Regatta gate don't build them, and the checked-in `blocks.wasm` hides a broken source. Blocks generates its
  bindings from `kiln/crates/kiln-plugin/wit` and `crates/fe-plugin/wit`, so a WIT change merges green and
  breaks the next grammar publish.
- **Keep the publish's per-plugin refusals fatal.** A draft release, an existing release holding other
  files or another SHA-256, or a name a release can't carry are integrity failures. They fail closed, as a
  language's do. Skipping a plugin at publish time would also drop it from the signed index, because
  `build-plugin-registry.sh` replaces every plugin entry, so the plugin would vanish for new installs.

## The change

1. **`scripts/check-plugin-registry.sh` (new).**
   - **Build check.** Writes a stub `index.json` (the shape `scripts/test-build-plugin-registry.sh`'s
     `fresh_out` writes) in a temp dir. Runs `scripts/build-plugin-registry.sh --plugins-dir extensions/plugins
     --out <tmp>` on it, which is the same build and manifest checks the publish runs. It fails, naming the
     plugin, when that fails. If `rustup` is there and `wasm32-wasip2` isn't installed, it adds the target.
     `--dry-run` is passed through for the test.
   - **Version check.** Find the base the way `scripts/ci-test-affected.sh` does: `--base <rev>`, else
     `REGATTA_BASE_SHA`, else `git merge-base HEAD main`. If there's no base, say so and skip this part. For
     each listed plugin directory (it has a `registry.toml`) that changed since the base, fail when its
     `extension.toml` version isn't higher than the base's by semver precedence. The message names the
     plugin, both versions and one changed file. Changes to these paths don't count: `tests/**`,
     `registry.toml`, `.gitignore`, `build.*` and the checked-in module the manifest's `wasm` names, since
     none of them is published. A plugin missing at the base passes.
2. **`scripts/test-check-plugin-registry.sh` (new).** Uses a temp git repo with a fixture plugin, built with
   `--dry-run` (no cargo, like `test-build-plugin-registry.sh`). These cases fail:
   - a `src/` change without a version raise
   - a lowered version
   - a manifest the build script refuses

   These pass:
   - a raised version
   - a tests-only change
   - a checked-in-module-only change
   - a new plugin
   - no base
3. **`regatta.toml`.** Add the command
   `plugins = 'scripts/ci-env.sh scripts/check-plugin-registry.sh'`. Add a stage `plugins` with `when = { paths
   = ["extensions/plugins/**", "kiln/crates/kiln-plugin/wit/**", "crates/fe-plugin/wit/**",
   "rust-toolchain.toml", "scripts/build-plugin-registry.sh", "scripts/check-plugin-registry.sh"] }`, and add
   it to `pipeline.gate`. Regatta asks a person to approve any `regatta.toml` change. That is expected.
4. **Same-version rebuilds from outside the plugin (WIT, toolchain) get a warning.**
   `scripts/publish-grammar-registry.sh` already downloads the published `index.json` for its freshness
   check. When that index lists a plugin with the same id and version but another `sha256`, print
   `::warning title=Plugin rebuilt under the same version::<id> <version>: <old sha> -> <new sha>; raise its
   version if users should get it` and carry on publishing. Add a case to
   `scripts/test-publish-grammar-registry.sh`: the warning is printed, and the dry-run still creates the new
   `<id>-<sha16>` release and uploads the index.
5. **`docs/release/plugin-registry.md`, "Releasing a new version".** The gate refuses a change to a plugin's
   published files without a version raise, and refuses a plugin that doesn't build. A rebuild driven from
   outside the plugin still publishes under the same version, with the warning.

Don't edit `.github/workflows/**`, `scripts/build-plugin-registry.sh` (T2150 and T2171 hold it) or a plugin's
own files. T2171 edits Blocks' `extension.toml` and `docs/release/plugin-registry.md`. If this lands first,
T2171's description change will need a Blocks version raise, which is this check doing its job.

## Implementation notes

- **Reused:** `scripts/build-plugin-registry.sh` as it is (the check's build part, `--dry-run` passed through);
  the base lookup follows `scripts/ci-test-affected.sh`; the publish script's `plugin_entries` now also reads
  the published index; the publish test's fake `gh` and `build_dist`.
- **Copies, for a follow-up.** Their shared home (a shell test support file, or a script both could source) is
  outside this card's scope.
  - The stub index: `fresh_out` at `scripts/test-build-plugin-registry.sh:49`, and
    `scripts/check-plugin-registry.sh:174`.
  - Test helpers: `fail`, `ok` and `make_plugin` at `scripts/test-build-plugin-registry.sh:15`, `:20`, `:27`, and
    at `scripts/test-check-plugin-registry.sh:21`, `:26`, `:32`. The new `make_plugin` takes an id and adds the
    unpublished files.
  - Version order: `key` and `compare` at `scripts/publish-preview-feed.sh:77` and `:87` order only `X.Y.Z` and
    `X.Y.Z-preview.N`. The check needs full semver precedence, so it has its own `precedence` at
    `scripts/check-plugin-registry.sh:103`.
- **The wasm target.** `rustup target list --installed` on the Mac where the gate runs, under the repository's
  1.98.1 toolchain, lists `wasm32-wasip2` (2026-11-27).
- **Naming a plugin that doesn't build.** The build script's cargo failure is a Python traceback, so the check
  counts the `plugin <id> ...` lines it printed and names the next directory in the script's own order.
- **Committed files.** The version check compares the base with `HEAD`, as the affected-tests script does; the
  build check builds the working tree. In a gate snapshot they're the same.
- **`--dry-run` publish.** The publish script's `--dry-run` reads no release, so it can't warn. C5's test case
  runs against the fake `gh`, which publishes nothing real.
- **Known gaps, as specified:** `build.*` includes a `build.rs`, which would change a plugin's module (none has
  one today). A renamed plugin directory counts as new.
- **Follow-up.** Nothing runs `scripts/test-check-plugin-registry.sh` automatically, as nothing runs
  `scripts/test-build-plugin-registry.sh`; the publish test runs through
  `crates/fe-registry/tests/publish_script.rs`.
