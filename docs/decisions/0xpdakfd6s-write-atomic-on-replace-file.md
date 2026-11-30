# One atomic write, on `replace_file` (Mac T2161)

Ten-plus files wrote a file atomically by hand: a unique temporary beside the
target, `create_new`, `write_all`, `sync_all`, a rename over the target, and a
`remove_file` if any of that failed. kiln-core gets one copy of it, composed
from what `platform/fs.rs` already had, and the five fe-config savers call it:

```rust
pub fn write_atomic(path: &Path, bytes: &[u8], options: WriteOptions) -> io::Result<()>
pub struct WriteOptions { private: bool, sync_dir: bool, create_dirs: bool }  // all false
```

## Why options rather than three functions

Each saver asked for a slightly different thing, and a card that migrates
callers must not change what any of them does. `private` (mode 0600) and
`sync_dir` are off for all five, because none of them did either before;
`create_dirs: true` is on for all five, because each had its own
`create_dir_all`. Three booleans with `Default` all-false keep every existing
site's behaviour literal, and a new caller that wants the stricter thing asks
for it rather than finding it on.

## The point of the card: the rename goes through `replace_file`

Of the five savers only `recent.rs` had any Windows retry. `harpoon`,
`whats_new`, `first_run` and `language_choices` called `fs::rename` straight,
so on Windows a scanner or indexer holding the target for a moment failed the
save. `write_atomic` renames through `platform::replace_file`, which retries
codes 5, 32 and 33 for a second, so all five now survive that window and
none of them had to grow its own retry.

`recent.rs` loses `retry_transient` from its write path, since `replace_file`
already covers it. It keeps it for the read in `RecentList::load`, which is a
different job: a file being written while it is read.

## What the tests pinned, and what that forced

The temp-name formula `<target>.<pid>.<n>.tmp` is kept exactly, with no cap on
how many names are tried, because fe-config's own tests plant symlinks at those
names and expect the write to walk past them: 2000 of them in
`crates/fe-config/tests/recent.rs` and 4 in `tests/whats_new.rs`. A tidier
formula, or a cap, would have failed tests that were right to exist. Worth
knowing before anyone "simplifies" the name.

## l10n, and a respec

Four `[[literal]]` entries in `crates/fe-config/l10n-allow.toml` excused the
temp-name format strings, which are now gone from those files. The lint errors
on an entry that matches nothing, so the entries had to go too - a file outside
the card's first scope, hence scope rev 2 rather than a quiet widening.
kiln-core's own literal is excused with `kiln_l10n::verbatim!`, as
`keymap.rs:50` does.

## The copies that are left (for a follow-up, not this card)

The card's scope was fe-config's five savers and kiln-core. These still write
atomically by hand, and the two that use `fs::rename` carry exactly the bug
this card removed from the savers:

| Site | Rename | Fits `write_atomic`? |
|---|---|---|
| `crates/fe-workbench/src/debug_breakpoints.rs:560` (`write_atomically`) | `fs::rename` | yes, as it stands |
| `kiln/crates/kiln-core/src/trust.rs:321` (`write`) | `fs::rename` | yes, with `private: true` |
| `kiln/crates/kiln-core/src/write.rs:1022` (settings) | `fs::rename`, conditional | no: it renames only if the file still matches, which is a different contract |
| `crates/fe-workbench/src/lane_record.rs:684` | `replace_file` | partly: already retries |
| `kiln/crates/kiln-plugin/src/{data.rs:280, cache.rs:138, grants.rs:1230}` | `replace_file` | partly: already retry |

`debug_breakpoints.rs` is the clearest: a second implementation of this
function, in the app, one `fs::rename` away from the same Windows failure.
`trust.rs` is the oddest, being a second copy inside the crate that now holds
the shared one, kept apart only by wanting mode 0600 - which `write_atomic`
takes as an option.
