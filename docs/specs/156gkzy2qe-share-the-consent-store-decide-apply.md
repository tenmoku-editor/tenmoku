---
task_uid: "01m8wqncyy64yt3h156gkzy2qe"
task: "T801"
rev: 2
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "Each pair listed in the spec (consent store and lock, evaluate/decide/apply/wake flow, file hashing, test executable script) has one implementation used by both LSP and debug adapter consent; lsp_consent.rs uses kiln_core::platform's write/create_dir/private instead of its own"
    required: true
    manual: false
  - id: "C2"
    text: "{\"stage\":\"vet\"}"
    required: true
    manual: false
  - id: "C3"
    text: "{\"stage\":\"test\"}"
    required: true
    manual: false
---

# Share the consent store, decide/apply flow, file hashing and test script helper between LSP and debug adapter consent (follow-up of T662 notes)

# Share the consent store, flow and hashing between LSP and debug adapter consent

T662 (extension debug adapters) kept `lsp_consent.rs` as is under its spec, so it wrote parallel copies. Its
Implementation notes (docs/specs/33yesdawdk-extension-contributed-debug-adapters.md) list them for the lead.
The line numbers are as of 55f85ec75, so recheck them after T799, T800 and T743 land:

- The locked, per-key consent file: `ConsentStore` and `locked` in `crates/fe-workbench/src/debug_consent.rs:1178,1237`
  and `crates/fe-workbench/src/lsp_consent.rs:784,979`. lsp_consent.rs also keeps its own `write`, `create_dir`
  and `private` (`:999-1041`), which `kiln_core::platform` already has (`write_atomic`, `create_private_dir`, `private`).
- The evaluate, decide, apply and wake flow of a consent global: `debug_consent.rs:1685-1893` and
  `lsp_consent.rs:1247-1512,1688`.
- Hashing a file: `debug_consent.rs:922` (non-blocking, regular files only) and `lsp_consent.rs:631`, which should
  read the same way.
- A test's executable script: `tests/debug_consent.rs:47`, `lsp_consent_tests.rs:464`, `tests/test_runner.rs:140`
  and `tests/test_run_view.rs:333`.

Factor each pair into one shared implementation used by both consent kinds. Behaviour must not change, and the
existing consent tests must pass unchanged. Name what you shared in the Implementation notes.

## Implementation notes

Shared, each now one implementation both consent kinds use:

- **Consent store and lock**: `crates/fe-workbench/src/consent_store.rs` `ConsentStore<F>` (generic over the
  file's contents, `ConsentFile`, whose entries are `ConsentEntry`s) and `locked`. It writes through
  `kiln_core::platform::write_atomic` (private, directory synced) and locks with `create_private_dir`/`private`;
  `lsp_consent.rs`'s own `write`, `create_dir` and `private` are gone. `lsp_consent::ConsentStore` is now
  `ConsentStore<lsp_consent::ConsentFile>`, its project and folder records an inherent impl on it, so its users
  (`run_consent.rs`, `lsp_project_consent.rs`, `lsp_consent_snapshot.rs`) are unchanged. The language servers' file
  is still left as it is, and the write refused, when it can't be read (`KEEP_UNREADABLE`, as it holds the
  project and folder records); the debug adapters' is still written over then. `Decision` and `Key` moved there
  too, re-exported from `lsp_consent`. A debug decision's "can't read" warning now uses the same
  `workbench-extensions-lsp-consent-unreadable` text (same English as before).
- **Evaluate, decide, apply and wake**: `consent_store::{evaluate, decide, apply, wake}`, over a `Kind` trait that
  `ExtensionConsent` and `DebugConsent` implement, each keeping the common state in a `Flow` (file, evaluated,
  entries, decided, kept, grants, snapshots, pending, evaluating, wake). The kinds supply only what differs: what
  an evaluation works from and works out per program, what is kept of a grant of something else (LSP: whether it
  is still intact; debug: the spec running it from its snapshot), what a grant hands on (`Kind::hand`), and
  where it goes (`Kind::handed`). The shared `lock` helper replaces both copies, and
  `Flow::unsnapshotted` replaces both grants' lookups of why a package couldn't be snapshotted.
- **Hashing a file**: `lsp_consent::hash_file` alone. Debug's `file_hash` is gone. `hash_file` checks that the path
  is a regular file before opening it, which debug's did, and still checks again once it's open without blocking.
  The package walk (`hash_file_or_why`) doesn't do the extra stat: the walk has already looked at each entry, and
  the extra stat slowed snapshot hashing enough to make the snapshot collection tests flaky under load.
- **A test's executable script**: `crate::tests::executable(path, text)` in `tests/mod.rs`, used by
  `tests/debug_consent.rs` (re-exported for `tests/debug_consent_snapshot.rs`), `lsp_consent_tests.rs`,
  `tests/test_runner.rs` and `tests/test_run_view.rs`.

`lib.rs` is outside the scope, so `consent_store.rs` is declared under `lsp_consent` (`#[path]`), as
`lsp_consent_snapshot.rs` is. Left for a follow-up, outside the scope: `lsp_consent_snapshot.rs:623`
`granted_servers` duplicates `ConsentStore::granted_packages` (which `debug_consent.rs` uses); it could call
`ConsentStore::new(file).granted_packages()`.

Carried findings T799 F3 and F4 (`debug_consent.rs`, the separator check in `hashes_and_links`): a variable read
as a list (a path list, a preload list, any other variable) that names the package is refused when the
snapshots' or the extension's folder holds a character its reader splits at, a single entry too (dyld splits
`DYLD_INSERT_LIBRARIES` at colons alone, so a space in the folder doesn't refuse it); an options variable is
looked at word by word, so a colon in another option (`--inspect=127.0.0.1:9229`) no longer refuses it. Covered by
`tests::debug_consent::a_separator_in_the_snapshots_path_refuses_only_lists_naming_the_package`, which fails
before the fix.

The scope gained `crates/fe-workbench/l10n-allow.toml` (rev 2): its `.{name}.{}.{}.tmp` entry for `lsp_consent.rs`'s
own temporary file name matched nothing once `write_atomic` replaced that writer, and the l10n lint fails on a
stale entry. The kinds' log-only names (`Kind::PROGRAM`, `ConsentFile::PROGRAMS`) are `verbatim!`, as logs are.
