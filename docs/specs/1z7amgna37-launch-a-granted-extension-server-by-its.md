---
task_uid: "01m7wj32k46hkvtr1z7amgna37"
task: "T717"
rev: 6
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "A granted server whose entrypoint is an internal symlink launches as \u003csnapshot\u003e/\u003centrypoint as spelled\u003e; a script it runs that loads a file relative to its own path ($0) finds it (Unix process test)"
    required: true
    manual: false
  - id: "C2"
    text: "In-package arguments and flag values that are internal symlinks are bound by their own spelling inside the snapshot; hashing and the symlink safety checks still use canonical targets"
    required: true
    manual: false
  - id: "C3"
    text: "Launches never read the live package directory, except through an unresolved path via an absolute alias of the package (pre-existing on main, review F5 withdrawn, tracked as T788); the existing lsp_consent* tests still pass"
    required: true
    manual: false
---

# Launch a granted extension server by its in-package path spelling, not a symlink's canonical target, so a symlinked entrypoint finds resources relative to $0 (review follow-up of T2024 F7) (Mac T2032)

Review follow-up of T2024 F7 (codex review bx73jv, candidate 5q9j4r, medium).

T2024 launches a granted extension language server from a read-only package snapshot, and binds the command, arguments and flag values to snapshot paths through a shared rebase helper (crates/fe-workbench/src/lsp_consent.rs ~199 and ~1357). That binding substitutes a symlink's canonical target for its entrypoint path. For example, with server.sh -> scripts/main.sh, `sh server.sh` receives <snapshot>/scripts/main.sh instead of <snapshot>/server.sh, so a server that sources `$(dirname "$0")/lib/util.sh` looks in scripts/lib and fails. Internal symlinks in packages are supported (node_modules/.bin wrappers are the common case), so this breaks real servers.

Fix: keep the snapshot-relative spelling of each in-package path (entrypoint, arguments, flag values) apart from the canonical path used for hashing and the symlink safety checks. Bind launches to <snapshot>/<that spelling>, never consulting live paths. The snapshot copy keeps internal symlinks as symlinks (or as copies at the link's own path), so the spelling resolves inside the snapshot.

Regression tests: a Unix process test where a package's entrypoint is an internal symlink whose script loads a resource relative to $0, and one where an in-package argument is a symlink. Both fail with T2024's binding. Put them in a new test file; the worker names them with rgt task respec --regression-test once they're written.

## Helium filing note

- Lent from the Mac as y153, the user's request (structural search SS1-SS9 on a user-approved design: one
  language per search, injected languages skipped, `inside` the only relational rule; user docs help 1-2).
- linux-ok: headless tests. The macOS gate runs when the batch lands on the Mac.
- Builds and loops: CARGO_TARGET_DIR inside your worktree, never /tmp.
- Windows: imports and helpers that only `#[cfg(unix)]` tests use go under `#[cfg(unix)]` too, or Windows Clippy
  fails with -D warnings (Mac T2028). Linux gates can't catch this.
- Golden and pin tests: a new command changes typed_command_ids_tests.rs and command_catalog_tests.rs; a new
  setting changes the settings schema/template goldens, settings_model.rs and the l10n files; a new binding can
  break binding-count tests in fe-gpui. If one fails that isn't in scope, widen it with `rgt task respec --scope`
  (it replaces the list, so pass the whole list) before you finish, and say why in the spec's Implementation notes.
- Criteria tests need full cargo test paths (`module::tests::name`, or `fe-x::binary name` for an integration
  test whose name exists in several binaries).
- Ask the lead (`herdr agent prompt wR7:p1 ...`) before rgt finish if anything in the criteria can't be met as
  written. Run rgt finish once, and wait for its result before you report.
- **Test layout (bugfix):** put the regression tests in a new submodule of the existing crates/fe-workbench/src/lsp_consent_tests.rs (`mod symlink_entry;` there, file crates/fe-workbench/src/lsp_consent_tests/symlink_entry.rs), not in a new file declared from lib.rs. A new module declared from a non-test file has no tests at base, and the regression check then fails the finish as infra. The lead set lsp_consent_tests.rs and lsp_consent_tests/** as test support paths. Name the tests with `rgt task respec --regression-test lsp_consent_tests::symlink_entry::<name>` before you finish. They must fail an assertion at base.
- Unix-only process tests: `#[cfg(unix)]` on the module and on its imports.

## Implementation notes

- `lsp_consent_prompt.rs` was added to the scope: it shows the path out of each
  recorded value, which now may carry the in-package spelling and may be a
  directory.
- An unrecorded name with `..` that stays inside the package is bound to the
  snapshot as spelled, whether or not it exists there (review F5). The call site
  says whether a name is a whole argument or a flag's value: only a whole flag
  is left alone, so a value that starts with `-` is bound.
- The package's root (`.`, `x/..`, its absolute path or an alias of it) is an
  in-package directory spelled by the empty path, bound to the snapshot's root
  (review F3, F5). A server argument `.` therefore names the package snapshot,
  not the workspace the server is launched in.
- An absolute link elsewhere that leads into the package is still bound, to what
  it leads to, as before this card.
- One `spell` routine replaces the separate component walks for evaluation and
  launch. Reused: the snapshot store's `hold`, and the tests' `extension`,
  `server`, `grant`, `launch` and `Recorder` helpers.
- An unrecorded path with `..` is followed through the held snapshot's links
  (`lsp_consent_snapshot::link_escapes`, reused) before it is bound, and a launch
  whose path ends outside the snapshot is refused (review F1: with `link -> .`,
  `link/link/../../x` leaves the package though its spelling never climbs out).
- Known limit, tracked as T788 and pre-existing on main: an unresolved path
  through an absolute alias of the package (`alias/missing/../server.sh`) is not
  recorded at evaluation, so a launch can't bind it.
- The link-following containment check covers every unrecorded `..` spelling
  `rebase` can bind, including a whole argument that starts with `-` (review F1,
  round 3: with `-link -> .`, `-link/../outside` bound outside the snapshot when
  `outside` existed beside it).
