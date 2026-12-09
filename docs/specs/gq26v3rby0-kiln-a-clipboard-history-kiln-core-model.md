---
task_uid: "01m9dwtgpcvmtv5vgq26v3rby0"
task: "T886"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-core tests tests::clipboard_history pass: order newest first with pins on top; equal to the newest merges; an older duplicate moves up; sensitive, whitespace-only and oversize text skipped; count eviction keeps pins; the byte cap evicts the oldest and is strict (a text with no room beside the pins is not kept; set_limits evicts down to it), so set_pinned's refusal of a pin past the cap is only a guard (unreachable once the cap is strict; review fy3gqf F2); remove; clear with and without pins; set_limits evicts at once"
    required: true
    manual: false
  - id: "C2"
    text: "kiln-ui test file clipboard_log passes: with the log installed write_text writes the clipboard and records; with none installed it only writes; set_recording(false) writes without recording; a TextField's copy and cut record Copy and Cut; a masked field's copy records nothing"
    required: true
    manual: false
  - id: "C3"
    text: "scripts/check-no-gpui.sh passes (kiln-core stays GPUI-free) and cargo clippy --workspace --all-targets -- -D warnings passes"
    required: true
    manual: false
  - id: "C4"
    text: "fastedit installs the ClipboardLog at startup (main.rs, beside the other app globals), so text fields' copies and cuts are recorded in the app; a fastedit main.rs test covers the install function the launch calls (review fy3gqf F1)"
    required: true
    manual: false
---

# kiln: a clipboard history (kiln-core model with pins and limits, kiln-ui global and write_text), with text fields' copy and cut recorded and masked fields never (Mac T2448)

# kiln: a clipboard history (kiln-core model, kiln-ui global and write_text), with text fields' copy and cut recorded

User request (2026-12-09): a searchable history of everything copied, cut
or yanked, in a picker. This card is the shared plumbing: a GPUI-free
history model in kiln-core, and in kiln-ui a global that holds it plus one
`write_text` helper that writes the system clipboard and records the text.
kiln-ui's own text fields switch to it. No picker yet (the Paste from History card), no editor
capture yet (the clipboard capture card). Design: `the clipboard history design (drafting notes)`.

## What to build

### kiln-core: `clipboard_history.rs`

`kiln/crates/kiln-core/src/clipboard_history.rs`, re-exported from
`lib.rs`:

```rust
pub struct ClipboardHistory { /* entries, limits, next id */ }
pub struct Entry { pub id: u64, pub text: Rc<str>, pub origin: Origin, pub at: SystemTime, pub pinned: bool }
pub struct Origin { pub kind: OriginKind, pub register: Option<char>, pub linewise: bool, pub sensitive: bool }
pub enum OriginKind { Copy, Cut, Yank, Delete, Terminal, External }
pub struct Limits { pub max_entries: usize /*100*/, pub max_entry_bytes: usize /*512 KiB*/, pub max_total_bytes: usize /*16 MiB*/ }
impl ClipboardHistory {
    pub fn new(limits: Limits) -> Self;
    pub fn set_limits(&mut self, limits: Limits);       // evicts at once
    pub fn record(&mut self, text: &str, origin: Origin, at: SystemTime) -> Option<u64>;
    pub fn entries(&self) -> impl Iterator<Item = &Entry>; // pinned (newest pin first), then the rest newest first
    pub fn get(&self, id: u64) -> Option<&Entry>;
    pub fn set_pinned(&mut self, id: u64, pinned: bool) -> bool;
    pub fn remove(&mut self, id: u64) -> bool;
    pub fn clear(&mut self, keep_pinned: bool);
}
```

Rules, each tested:
- Not recorded: `sensitive`, empty or whitespace-only text, text over
  `max_entry_bytes` (returns `None`).
- A text equal to the newest unpinned entry's merges into it: its `at` and
  `origin` become the new ones, no second row (so vim's `"+y`, which both
  writes the clipboard and stores a register, is one entry). Equal to an
  older entry: that entry moves to the top with the new origin (one row
  per text).
- Over `max_entries` unpinned, or `max_total_bytes` in all, the oldest
  unpinned go first; pinned are never evicted (pins count toward the byte
  cap only, and a pin past it is refused: `set_pinned` returns false).
- `Rc<str>` so a picker's rows share the text.

No GPUI (`scripts/check-no-gpui.sh` covers kiln-core).

### kiln-ui: `clipboard.rs`

`kiln/crates/kiln-ui/src/clipboard.rs`, `pub mod clipboard`:

- `ClipboardLog(Rc<RefCell<ClipboardHistory>>)` as a GPUI `Global`, and a
  `recording: bool`. The app installs it (`ClipboardLog::install(cx,
  limits)`); with none installed, nothing is recorded (every existing test
  app).
- `pub fn write_text(cx: &mut App, text: String, origin: Origin)`: writes
  `ClipboardItem::new_string(text)` to the system clipboard, then records
  it (`SystemTime::now()`). `pub fn record(cx, text, origin)`: records only.
- `pub fn history(cx) -> Option<Rc<RefCell<ClipboardHistory>>>`,
  `set_recording(cx, bool)`; observers notified on change
  (`cx.notify`-able: a `changed` counter or `observe_global` works).
- `kiln/crates/kiln-ui/src/text_field.rs` copy and cut (`:422`, `:431`)
  call `write_text` with `Copy`/`Cut`. Masked fields still write nothing
  (unchanged: they never reach it).

## Files

- `kiln/crates/kiln-core/src/clipboard_history.rs` (new),
  `kiln/crates/kiln-core/src/lib.rs`,
  `kiln/crates/kiln-core/src/tests/clipboard_history.rs` (new),
  `kiln/crates/kiln-core/src/tests/mod.rs`
- `kiln/crates/kiln-ui/src/clipboard.rs` (new), `kiln/crates/kiln-ui/src/lib.rs`,
  `kiln/crates/kiln-ui/src/text_field.rs`,
  `kiln/crates/kiln-ui/tests/clipboard_log.rs` (new)

## Precedent

`d27aae7da` (a GPUI-free module added to kiln-core with
`src/tests/<name>.rs`, used from GPUI crates). Lint with `cargo clippy
--workspace` (kiln crates aren't default members).

## Reuse

`kiln_core::platform` time is not needed (`SystemTime` only); masked-field
behaviour stays `TextField`'s. Card 08 routes fe-gpui's
`ViewHost::write_clipboard` through `write_text`, and phase 2 the other
`cx.write_to_clipboard` sites (listed in `the clipboard history design (drafting notes)`), so there
is one write path, not a recorder per site.

## Tests (new files)

- `kiln-core` `tests::clipboard_history`: record and order; merge with the
  newest; an older duplicate moves up; sensitive / whitespace / oversize
  skipped; count eviction keeps pins; byte cap evicts oldest; pin refused
  past the byte cap; remove; clear with and without pins; `set_limits`
  evicts at once.
- `kiln-ui` `tests/clipboard_log.rs` (a `TestAppContext`): with the log
  installed, `write_text` puts the text on the test platform's clipboard
  and records it; with none installed it only writes; `set_recording(false)`
  writes without recording; a `TextField` copy and cut record `Copy` and
  `Cut`; a masked field's copy records nothing.

## Implementation notes

- **The byte cap is strict** (review fy3gqf F2): unpinned entries,
  the newest included, are evicted oldest first until the total fits, so a
  text with no room beside the pins isn't kept (`record` returns `None`).
  Pinning an existing entry doesn't change the total, so with the cap kept
  every entry already fits beside the pins: `set_pinned`'s refusal of a
  pin past the cap is only a guard. Revision 2 narrowed C1 to say so.
  Pins alone may pass a lowered cap; they stay, and nothing unpinned is
  kept until there's room. A `max_entries` of 0 keeps nothing unpinned.
- A text equal to a pinned entry merges into the pin (new origin and time;
  the pin keeps its place), so there's one row per text.
- Pins are ordered by when they were pinned, newest first. An unpinned
  entry rejoins the rest by its last record, and can be evicted at once if
  the count is then over.
- `set_limits` also drops unpinned entries over a lowered
  `max_entry_bytes`.
- `Entry` clashes with keymap's `kiln_core::Entry`, so lib.rs re-exports
  only `ClipboardHistory`; the rest are `kiln_core::clipboard_history::*`,
  and `kiln_ui::clipboard` re-exports them for hosts.
- kiln-ui: `clipboard::update(cx, f)` changes the history (pin, remove,
  clear, limits) and notifies `observe_global::<ClipboardLog>`
  observers; `generation(cx)` counts changes; `is_recording(cx)`.
- Reused: GPUI's global/observer plumbing, the masked-field test harness
  pattern (`src/tests/text_field_masked.rs`). No new widget.
- Review round 1: F3 fixed (recording a pinned text again makes it the
  newest record, so unpinned it rejoins the rest at the top; test
  `a_pin_recorded_again_rejoins_the_rest_as_the_newest`). Disputes of F1
  and F2 were rejected in round 2, so revision 2 fixes both: the strict
  cap above, and fastedit's `main.rs` installs the log at launch
  (`install_clipboard_log`, beside `system_a11y::install`; test
  `tests::the_launch_installs_the_clipboard_log`, C4), with main.rs added
  to the scope.
