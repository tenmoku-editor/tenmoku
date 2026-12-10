---
task_uid: "01m9f4f7wcn7qaetq8n9kxzj8w"
task: "T896"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-vim test file register_writes passes: yy, \"ayw, dd twice, \"_dd and x queue the writes 0, a, 1 (then shifted), nothing and -; take_writes drains; the queue keeps at most 64"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui tests view::clipboard_history_tests pass: cmd-c and cmd-x record Copy and Cut; vim yiw and \"bdd record Yank \"0 and a linewise Delete \"b; \"+yy records one entry; with no log installed copy still writes the clipboard"
    required: true
    manual: false
  - id: "C3"
    text: "fe-config test file clipboard_settings passes: defaults, ranges, and a project file's [clipboard] dropped with a warning"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench tests tests::clipboard_settings pass: a reload with history = false empties the log and stops recording; a lower history_max_entries evicts at once"
    required: true
    manual: false
  - id: "C5"
    text: "the fe-vim register and ex_registers tests pass unchanged"
    required: true
    manual: false
---

# Clipboard history records the editor's copies and cuts and every vim yank and delete with its register; user-only [clipboard] settings turn it off and set its limits (Mac T2449)

# Clipboard history records the editor's copies and cuts and every vim yank and delete, with its register; [clipboard] settings

Fills T2448's history from the editor: `editor.copy`/`editor.cut` (and
vim's `"+`/`"*` writes, which go the same way) and every vim register
write (yank, delete, change into `"`, `0-9`, `a-z`, `-`; never `_`), each
with the register it went to. Settings `[clipboard]` turn it off and set
the limits. Nothing shows it yet (the Paste from History card is the picker).

## What to build

### Editor

`ViewHost::write_clipboard` (`crates/fe-gpui/src/commands.rs:366`) calls
`kiln_ui::clipboard::write_text(cx, text, origin)`. The origin's kind is
`Cut` when the command being dispatched is `editor.cut`, else `Copy`
(carry the command into `ViewHost`, or a `cutting` flag set around the
dispatch; `linewise` from `EditorModel::copy_text`'s flag when known, else
`text.ends_with('\n')`).

### Vim registers

- `crates/fe-vim/src/register.rs`: `Registers::write` appends each write it
  stores to a `written: Vec<RegisterWrite>` (`RegisterWrite { name:
  Option<char> /* as stored: '0' for a named '"' */, kind: Write, value:
  Register }`), skipping `_`; `pub fn take_writes(&mut self) ->
  Vec<RegisterWrite>` drains it. At most 64 queued (older dropped) so a
  host that never drains doesn't grow. `Registers` stays `Clone + Eq`
  (`written` ignored by `PartialEq`, or compared; say which in the
  module docs).
- `crates/fe-gpui/src/vim.rs`: after each vim dispatch returns (where the
  editor's dispatch hands the shared `Registers` back, near `:2735`),
  drain `take_writes()` and `kiln_ui::clipboard::record` each: `Yank` or
  `Delete` (`Write::Delete`), `register` the name (`None` → `"`),
  `linewise` from the `Register`, a block's text as its rows joined. A
  `"+y` also reached `write_clipboard`: T2448's merge rule keeps one entry
  (the register origin wins as the newer).

### Settings and install

- fe-config `[clipboard]` table (`ClipboardSettings` in
  `crates/fe-config/src/settings.rs`): `history: bool` (true),
  `history_max_entries: u32` (100, 1–1000), `history_max_entry_kb: u32`
  (512, 1–8192), `history_terminal: bool` (false, read by a later card),
  `history_persist: bool` (false, read by a later card). **User-only**: a
  project file can't set any (drop the table in the project filter as
  `terminal.clipboard_write` is, `e91fdc2c8`).
- `crates/fe-workbench`: install `ClipboardLog` once at app init
  (`crates/fe-workbench/src/lib.rs` `init`) with the user's limits, and on
  settings reload (`workbench_root.rs`, beside `reload_embedded_shading`)
  `set_limits`; `history = false` → `clear(false)` and
  `set_recording(false)`.
- Docs: `docs/user/src/editing.md` (a "Clipboard history" paragraph: what
  is recorded, that it's memory-only and cleared on quit),
  `docs/user/src/reference/settings.md`.

## Files

- `crates/fe-gpui/src/commands.rs`, `crates/fe-gpui/src/vim.rs`,
  `crates/fe-gpui/src/view/clipboard_history_tests.rs` (new),
  `crates/fe-gpui/src/view.rs` (its `#[cfg(test)] mod` line)
- `crates/fe-vim/src/register.rs`, `crates/fe-vim/tests/register_writes.rs` (new)
- `crates/fe-config/src/settings.rs`, `crates/fe-config/src/settings_model.rs`,
  `crates/fe-config/settings.schema.json`, `crates/fe-config/settings-template.toml`,
  `crates/fe-config/l10n/en-US/settings.ftl`,
  `crates/fe-config/l10n/en-US/settings-template.ftl`,
  `crates/fe-config/tests/fixtures/qps-ploc/settings-template.ftl`,
  `crates/fe-config/tests/clipboard_settings.rs` (new)
- `crates/fe-workbench/src/lib.rs`, `crates/fe-workbench/src/workbench_root.rs`,
  `crates/fe-workbench/l10n/en-US/settings.ftl`,
  `crates/fe-workbench/src/tests/mod.rs`,
  `crates/fe-workbench/src/tests/clipboard_settings.rs` (new)
- `docs/user/src/editing.md`, `docs/user/src/reference/settings.md`

## Precedent

`e91fdc2c8` (a user-only clipboard setting: fe-config files,
`settings_model.rs`, project filter, docs); `5451d0e4d` (a setting applied
live on reload in `workbench_root.rs`).

## Reuse

Card 07's `kiln_ui::clipboard::{write_text, record}` and its merge rule
(no dedupe here); `Registers::write`'s existing routing (no second register
model); `ViewHost` as the one editor clipboard write path.

## Tests (new files)

- `crates/fe-vim/tests/register_writes.rs` (headless, through the
  `headless.rs` host): `yy`, `"ayw`, `dd` twice, `"_dd`, `x` queue the
  right names and kinds (`0`, `a`, `1` then shifted, nothing, `-`);
  `take_writes` drains; the 64 cap.
- `crates/fe-gpui/src/view/clipboard_history_tests.rs` (a window with the
  log installed): `cmd-c` and `cmd-x` record `Copy` and `Cut`; vim `yiw`,
  `"bdd` record `Yank "0` and `Delete "b` (linewise); `"+yy` records one
  entry; with no log installed, copy still writes the clipboard.
- `crates/fe-config/tests/clipboard_settings.rs`: defaults, ranges, a
  project file's `[clipboard]` dropped with a warning.
- `tests::clipboard_settings` (fe-workbench): settings reload with
  `history = false` empties the log and stops recording; a lower
  `history_max_entries` evicts at once.

## Implementation notes

- **Reused**: kiln-ui's `clipboard::{ClipboardLog, write_text, record,
  update, set_recording, history}` (T886) and its merge rule; fe-gpui
  reaches it as `fe_ui::clipboard` (fe-ui *is* kiln-ui, so no new
  dependency); `Registers::write`'s routing; `ViewHost::write_clipboard` as
  the one editor write path; fe-config's `drop_table` project filter;
  `install_icon_theme`'s `GlobalSettings` observer pattern.
- **fe-vim**: `RegisterWrite { name, kind, value }` queued by
  `Registers::write` (`take_writes`, `WRITES_MAX` = 64, oldest dropped).
  `name` is the register stored: the named one (`"`→`0`, `A-Z`→`a-z`,
  `*`→`+`), else `0` for a yank, `1` for a numbered delete, `-` for a small
  one. An append to `A-Z` queues the appended part. The queue sits in a
  `WriteQueue` newtype whose `PartialEq` is always true, so `Registers`'
  equality ignores it (module docs say so); a clone copies it.
- **fe-gpui**: `editor.copy`/`editor.cut` set a thread-local `COPYING`
  (kind, whole rows: every selection empty, as `copy_text` decides) around
  the dispatch, read by `ViewHost::write_clipboard`; any other write (vim's
  `"+`/`"*`) is a `Copy`, linewise if it ends in `\n`. Adding a `ViewHost`
  field instead would have touched `syntax_objects_tests.rs` and
  `function_bounds_tests.rs`, out of scope. Both register hand-back sites in
  vim.rs (`dispatch_vim`, `register_typing`) drain `take_writes()` into
  `clipboard::record` (`None` → `"`).
- **fe-workbench, deviation**: the log follows only the app's settings
  (`kiln::GlobalSettings`, observed from `crate::init` via
  `Workbench::install_clipboard_log`), not `reload_settings`. The history is
  app-wide, and a window's settings event can carry defaults while the
  user's file doesn't parse (the `install_icon_theme` precedent, T1362 F1),
  which would turn history back on or reset limits. `init` runs before kiln
  sets `GlobalSettings` in the app, so the observer applies the user's
  limits at startup. `tests::clipboard_settings` drives a real settings
  service reload, and checks a window's event leaves the log alone.
- **Scope**: added `config.ftl`, `l10n-allow.toml` and `src/tests/l10n.rs`
  for the new `PROJECT_CLIPBOARD` warning (as `PROJECT_UPDATE`), and the
  real qps-ploc fixture path (`src/tests/fixtures/…`). `crates/fe-gpui/Cargo.toml`
  is in scope but unchanged.
- **Follow-up candidates**: `crates/fastedit/src/main.rs:603`
  `install_clipboard_log` still installs a default log before `init`; the
  workbench keeps it (installs only if none) and applies the settings, so
  it is now redundant. fe-gpui's other direct clipboard writes
  (`hex_viewer.rs:974`, `hover.rs:1135`, `file_viewer.rs:644`) bypass the
  history. `history_terminal` and `history_persist` are parsed but read by
  later cards; their docs say "not in effect yet".
