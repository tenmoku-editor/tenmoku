---
task_uid: "01m7zmq1nvb6ebmx8ejbxmsj72"
task: "T743"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Test tests::debug_consent::a_retargeted_link_chain_to_a_file_asks_again passes (cargo nextest run -p fe-workbench debug_consent): an entry resolving to a regular file through a chain of links (e.g. mods/m.py -\u003e ../current/m.py with current a directory link) has its whole chain and canonical endpoint in the consent hash, so retargeting a link in the chain asks again even when the endpoint's contents are identical; cycle detection kept (review F9)"
    required: true
    manual: false
  - id: "C2"
    text: "Test tests::debug_consent::a_fifo_named_by_an_adapter_never_blocks passes: the debug invocation is built without lsp_consent.rs's Invocation::of, and commands and named inputs are read only through debug_consent.rs's safe reader, so a FIFO named as the command or an input returns a nonmatching invocation without blocking (review F18)"
    required: true
    manual: false
---

# Debug consent: hash the symlink chain of entries that resolve to files, and build the invocation without Invocation::of's blocking open (T662 review F9, F18 follow-up) (Mac T1859 follow-up)

# Debug consent: symlink chains through file entries, and no blocking open before the safe reader (T662 review F9, F18)

Follow-up from T662 (Mac T1859), whose C7 was narrowed (rev 7) to directory-symlink mappings along the listed extension paths. The user chose to narrow and file the rest (2026-11-21).

## Problem

- **F9 (high, remainder):** an entry that resolves to a regular file through a chain of links, e.g. `mods/m.py -> ../current/m.py` where `current` is itself a directory link, is classed `TreeFile::Inside` and hashed by contents only. Its chain isn't recorded, so retargeting `current` to a folder holding an identical `m.py`, or moving the chain, changes nothing the consent hash sees.
- **F18 (medium):** `invocation_and_...` builds the debug invocation with `lsp_consent.rs`'s `Invocation::of`, which runs `is_file` and then a blocking open before `debug_consent.rs`'s safe reader. So a FIFO or a slow device named by an adapter can block.

## What to build

- Record and hash every entry's complete symlink chain and canonical endpoint, `TreeFile::Inside` entries included, with cycle detection kept.
- Build the debug invocation without `Invocation::of`, reading commands and named inputs only through the safe reader.

Tests go in `crates/fe-workbench/src/tests/debug_consent.rs`, beside T662's.

## Implementation notes

- F9: `tree_hash_links` now hashes, for a `TreeFile::Inside` entry reached
  through any link, the canonical endpoint and the whole chain, and adds the
  chain to `Links`. Reused `kiln::extensions::symlinks_along` (it has the
  cycle bound), `chain_text` and `links_moved`. Entries with no link hash as
  before.
- F18: `invocation_and_links` builds `Invocation` itself, reusing
  `lsp_consent::package_hash`, and reads the program and named inputs with
  `file_hash` (on `open_for_reading`). A program that isn't a regular file,
  wherever it is, and a FIFO named outside the extension are unverifiable.
  Other files outside the extension are still not read.
- A grant for a program named through a link inside its package is asked
  about once more: its entry no longer carries `Invocation::of`'s spelling
  suffix, which only a language server's snapshot launch reads.
- Review F1 (round 1): `lsp_consent.rs`'s `hash_file_or_why`, which the
  whole-package hash (`package_hash`) and an outside class path folder's
  (`workspace_tree_hash`) read through, opens with
  `kiln_core::platform::open_for_reading` and rejects what isn't a regular
  file once open, so a file swapped for a FIFO after the walk's look isn't
  waited on. Limits and hash format are unchanged. `debug_consent.rs`'s
  `file_hash` now reads through the same `hash_file`, after its own look.
