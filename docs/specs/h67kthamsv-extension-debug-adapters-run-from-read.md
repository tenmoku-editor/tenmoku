---
task_uid: "01m8wg41vb0d6hehh67kthamsv"
task: "T799"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "A granted extension debug adapter launches from a read-only snapshot of its package: a test that changes the live package after the grant (replacing the adapter command or a file it loads) shows the launch still runs the granted contents"
    required: true
    manual: false
  - id: "C2"
    text: "In-package paths in adapter command and args, including ':'-separated path lists, are rebased onto the snapshot by code shared with lsp_consent_snapshot.rs, not a copy"
    required: true
    manual: false
  - id: "C3"
    text: "Review F1 (round 3): once any later entry of a switch-attached path list (e.g. -I, -Xbootclasspath/a:) lies in the package, every entry of that list is anchored to the snapshot, including a first entry that does not exist; e.g. with mods in the package, -Imissing:mods launches as -I\u003csnapshot\u003e/missing:\u003csnapshot\u003e/mods. Launch tests cover this ordering both as an adapter argument and inside an options variable"
    required: true
    manual: false
  - id: "C4"
    text: "{\"stage\":\"vet\"}"
    required: true
    manual: false
  - id: "C5"
    text: "{\"stage\":\"test\"}"
    required: true
    manual: false
---

# Extension debug adapters run from read-only package snapshots, like LSP servers (follow-up of T662)

# Extension debug adapters run from read-only package snapshots, like LSP servers

The user ruled on 2026-12-02 that T662 narrows: its adapters are gated by lsp_consent.rs's consent rules
(the whole-package grant, Mac T1978) but without Mac T2024's package snapshots. This card adds the snapshots.

## Problem

A granted LSP server runs from a read-only snapshot of its extension package
(`crates/fe-workbench/src/lsp_consent_snapshot.rs`), so changing the live package after the grant can't
change what runs. After T662, a granted debug adapter still runs from the live extension folder. It is
checked at each launch, but the folder can change between that check and the exec (TOCTOU).

## What to build

Launch a granted extension adapter from the same kind of snapshot. Share `lsp_consent_snapshot.rs`'s
snapshot and in-package path rebasing rather than copying them. Rebase in-package paths in adapter
`command` and `args`, including path lists such as JVM `-cp a:b`, which T662 review F19 found staying
relative. Where rebasing on the snapshot makes one of debug_consent.rs's per-runtime path parsers
unnecessary, remove that parser, and record which ones went in the Implementation notes.

## Related

T742 (F16 Ruby -r/-I, F19 class-path lists) and T743 (F9 link chains, F18 Invocation::of check-then-open)
overlap this card. Before starting, check which of their findings this card closes and record it, so the
lead can narrow or close them.

## Implementation notes

**What changed.** A granted extension adapter is launched from a read-only copy
of the package granted, in `extensions-debug-packages/<package hash>` beside
the consent file. Evaluation snapshots the package, reads what it hashes there
and writes it as installed, so the user is asked about installed paths. What's
handed to the registry and launched is that invocation with each in-package
path on the snapshot (`debug_consent::bound`). `debug_consent::Check::held`,
used by the registry's check and by the launcher's gate, holds and re-hashes
the snapshot and requires the spec to be exactly what runs the granted
invocation from it. The launched process keeps the hold
(`FromSnapshot`).

**Shared, not copied** (C2):
- `lsp_consent_snapshot.rs` gained `Store` (a store's directory and which
  hashes its consent file grants; the adapters have their own, so neither
  kind's collection removes the other's), `Running` (the launch's hold, was
  `lsp_consent.rs`'s `Gone`) and `Package` (the rebasing that was
  `lsp_consent.rs`'s `rebase`, `unrecorded_spelling`, `escapes` and `unbound`).
  `Package` now also rebases path lists entry by entry, so language servers'
  arguments with lists of absolute in-package paths are bound too.
- Reused as they are: `Snapshots`, `Session`, `Hold`/`Held`, `resolve`,
  `spelling_in_package`, `stays_inside`, `under`, and `debug_consent.rs`'s own
  `readings`, `word_parts`, `option_words` and `env_kind`. Anchoring and
  binding are one walk (`placed`) over them.
- Tests reuse `tests/debug_consent.rs`'s fixtures (made `pub(super)`),
  fe-dap's `FakeLauncher` and `LocalLauncher`.

**Parsers removed: none of the per-runtime ones.** Rebasing the paths a spec
writes doesn't say which relative names are the extension's rather than the
debuggee's folder's, nor which files outside the package a class path or
Ruby's lookup reaches, and T742's and T743's tests pin both. So the readers
(`jvm_readings`, `ruby_readings`, `option_words`, `word_parts`) stay. What went:
the local `LIST_SEPARATOR`, `anchored_names`/`anchored_value` (now `placed_*`),
`invocation_of`/`invocation_and_links`, and `handed_links` with the withholding
it did: a link retargeted in the installed package can't change what runs, so
it only asks again.

**T742 and T743.** Both landed on main before this card (173b58e55, 2b7510394),
so nothing in them is left for it to close. F19 (class-path lists) and F9 (link
chains) are now also covered by the snapshot for anything in the package; F16
(Ruby's `-r`/`-I`) and F18 (the blocking open) are theirs alone. The decision
record's limits for T742, T743 and T799 are removed.

**Scope** was widened by respec: `lsp_consent.rs` (its rebasing moved out),
`tests/debug_consent.rs` (below), `l10n/en-US/debug.ftl` (the refusal's words
when the copy is missing or changed) and the decision record.

**Existing tests changed on purpose.** Assertions that an in-package change
refuses the start or launch of what was granted now say it still launches what
was granted, from the snapshot; that it asks again, that an outside change
refuses, and that an old session can't relaunch after a replacement grant are
unchanged. Fixtures' absolute links into their own package became relative, as
a package with an absolute one can't be snapshotted (the language servers'
rule). The tests' directories are made writable before removal (`TempDir`), so
the read-only copies don't stay in `/tmp`.

**Review round 1, F1.** A list in an argument or option of any program is
anchored entry by entry (`anchored_list`) when some entry is in the package, so
a missing entry, or an absolute one before a relative one, no longer leaves the
rest to the folder the adapter starts in. Round 2: nor does one attached to a
switch or a `key=`, its entries bare names or not (`Package::entry_path` rebases
the first). Round 3 (C3): after a one-letter switch the first entry is the
extension's too, there or not (`-Imissing:mods`); a switch starting `-X` or
`--` ends at its `:`.

**Review of the fifth hand-in.** F2: every relative entry of such a list is
anchored, an empty one, a number or one under `~` included. F3: the separator
check of the directory's and the snapshot's paths covers any list naming the
package, not only a runtime's.

**T800 on main.** Its prompt test
`a_changed_package_asks_about_its_debug_adapter_again` asserted that a start
after an in-package change is refused. Under the snapshot it launches what was
granted. `Check::held` now hashes the installed package as T662's check did,
and on a difference has the adapters worked out again, so the prompt still asks
with no reload. The test's two refusals before the new grant became launches
(scope widened by respec to `lsp_consent_prompt_tests.rs`). The launch after the
replacement grant is still refused.

**Limits.** Not grantable: a package the snapshot refuses, and a spec that names
the installed directory inside other text (`sh -c ". <dir>/x"`), through a path
that climbs out and back, or through a link elsewhere. A snapshot changed while
the session holds it stays refused until a later session, as a language
server's does.
