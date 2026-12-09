---
task_uid: "01m9bxtn9gzw888q8xa5v3dpb1"
task: "T2401"
rev: 1
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "No copy left: rg -n 'localtime_r|localtime_s|_localtime64_s|719_?468|146_?097' crates kiln/crates --glob '*.rs' matches only kiln/crates/kiln-core/src/platform/local_time.rs, and rg -n 'fn (civil|rfc3339)\\b' crates kiln/crates --glob '*.rs' finds nothing"
    required: true
    manual: false
  - id: "C2"
    text: "kiln-core's new tests pass: tests::local_time::civil_from_days_inverts_days_from_civil, tests::local_time::local_reads_the_zones_fields, tests::local_time::utc_rfc3339_is_to_the_millisecond, plus the moved platform::local_time::tests::the_offset_is_the_time_zones (its child filter updated)"
    required: true
    manual: false
  - id: "C3"
    text: "The existing tests for the sites pass unchanged: fe-vim when_reads_as_nvim_prints_it, fe-workbench times_are_rfc3339_in_utc and the local_history_view and plugin_log tests, kiln-platform crash_report::tests::stamps_are_utc_and_sort, fe-gpui vim::local_time_tests::undolist_shows_local_times, fe-project a_bind_mounted_project_trashes_on_its_own_mount (Linux); output of every caller unchanged except a leap second shows :59"
    required: true
    manual: false
  - id: "C4"
    text: "scripts/check-no-gpui.sh passes, including python3 scripts/check_kiln_boundary.py: fe-vim, fe-project and kiln-core stay GPUI-free and OS cfgs stay in kiln-core/src/platform"
    required: true
    manual: false
  - id: "C5"
    text: "Windows twins handled: local_history_view.rs's #[cfg(windows)] local_stamp and plugin_log.rs's localtime_s branch are deleted, the _localtime64_s path lives only in kiln-core's local_time.rs, and cargo clippy -p kiln-core --tests --target x86_64-pc-windows-msvc -- -D warnings passes (recorded in Implementation notes)"
    required: true
    manual: false
---

# kiln-core platform::local_time: civil_from_days, days_from_civil, local() and utc_rfc3339 in one GPUI-free home (moved from kiln-platform, re-exported); the four civil-date copies, two rfc3339 copies and three localtime_r copies use it (T2300 F5 follow-up)

Source: T2300 (landed b9813d0c0), spec `docs/specs/n3jqd4bq66-vim-over-the-undo-tree-g-and-g-step.md`, "Limits and follow-ups": review F5 (civil-date copies) and the three `localtime_r` copies left on the lead's call. Every file:line below was re-checked on `main` at b9813d0c0.

# One home for civil dates and local time: kiln-core's `platform::local_time`

## Why

The same date arithmetic and C-library local-time call are written out five and four times:

Civil-from-days (Howard Hinnant's `civil_from_days`, the `719_468` / `146_097` constants):
- `crates/fe-vim/src/ex/undolist.rs:117` `civil(days) -> (i64, i64, i64)`
- `crates/fe-workbench/src/agent_audit.rs:239` `civil(days) -> (i64, u32, u32)`
- `crates/fe-workbench/src/git_blame.rs:865` inline in `date()`
- `kiln/crates/kiln-platform/src/crash_report.rs:642` `civil(days) -> (i64, u32, u32)` (not in T2300's list; same function as agent_audit's)
- the inverse, `days_from_civil`, already in `kiln/crates/kiln-platform/src/local_time.rs:45` (private)

`agent_audit.rs:223` `rfc3339` and `crash_report.rs:626` `rfc3339` are also the same function (UTC, to the millisecond).

Local broken-down time from the C library:
- `crates/fe-workbench/src/local_history_view.rs:55` (`localtime_r`) and its Windows twin `:75` (`_localtime64_s` declared by hand)
- `crates/fe-workbench/src/plugin_log.rs:145` `stamp` (`localtime_r` on unix, `libc::localtime_s` on Windows)
- `crates/fe-project/src/fs_ops.rs:1265` `freedesktop::deletion_date` (`libc::time` + `localtime_r`; Linux-only module)
- `kiln/crates/kiln-platform/src/local_time.rs:69/84` (the one T2300 added, unix + Windows)

## Where it goes, and why there

`kiln_platform` can't be the home: it depends on gpui, and fe-vim and fe-project are core crates that `scripts/check-no-gpui.sh` keeps GPUI-free (neither is in its `UI_CRATES`).

`kiln-core` fits every user:
- GPUI-free (checked by `check-no-gpui.sh`; not in `UI_CRATES`).
- `kiln/crates/kiln-core/src/platform/` is one of the two `OS_DIRS` `scripts/check_kiln_boundary.py` allows OS cfgs in, so the unix/Windows `local_fields` branches stay legal there.
- fe-vim and fe-project already have kiln-core in their normal dependency tree (through fe-host; `cargo tree -p fe-vim -e normal` lists it), so a direct `kiln-core.workspace = true` edge adds no crate to their builds. fe-workbench already depends on it directly.
- It already takes libc on unix for its platform layer.

Precedent: K1.3a (b6b9c5303) moved fe-keymap's modules into kiln-core with their tests and history and left a re-export facade; kiln-platform already re-exports kiln-core items (`pub use kiln_core::Os`, `kiln/crates/kiln-platform/src/lib.rs:50`).

## The change

1. `git mv kiln/crates/kiln-platform/src/local_time.rs kiln/crates/kiln-core/src/platform/local_time.rs` (history kept); declare `pub mod local_time;` in `kiln/crates/kiln-core/src/platform/mod.rs`. Its unit tests move with it; the child-process filter in `the_offset_is_the_time_zones` becomes `platform::local_time::tests::the_offset_is_the_time_zones`.
2. `kiln/crates/kiln-platform/src/lib.rs`: `pub mod local_time;` becomes `pub use kiln_core::platform::local_time;`, so `kiln_platform::local_time::utc_offset` (fe-gpui `vim.rs:1374`, fe-vim doc comments) keeps working unchanged. Update the crate doc line that names it.
3. `kiln/crates/kiln-core/Cargo.toml`: the libc target becomes `cfg(any(unix, windows))` (the Windows branch uses `libc::tm`), comment naming `src/platform/local_time.rs`. `kiln/crates/kiln-platform/Cargo.toml`: drop its libc block (nothing else in kiln-platform/src uses libc; check with `rg 'libc::' kiln/crates/kiln-platform/src`).
4. Public API in `kiln_core::platform::local_time` (alongside the existing `utc_offset`):
   - `pub fn civil_from_days(days: i64) -> (i64, u32, u32)`: year, month 1–12, day, for `days` after 1970-01-01, proleptic Gregorian.
   - `pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64`: the existing private one, made public (argument types to match).
   - `pub struct LocalTime { pub year: i64, pub month: u32, pub day: u32, pub hour: u32, pub minute: u32, pub second: u32 }` (the existing `LocalFields`, renamed and made public; `Clone, Copy, Debug, PartialEq, Eq`).
   - `pub fn local(unix_secs: i64) -> Option<LocalTime>`: the C library's local time at that moment (`localtime_r` on unix, `_localtime64_s` on Windows, `None` elsewhere or when the call fails). `utc_offset` is built on it as now.
   - `pub fn utc_rfc3339(time: SystemTime) -> String`: `2026-12-04T10:15:02.123Z`, the shared body of the two `rfc3339` copies.
5. Callers switch and their copies go:
   - fe-vim `ex/undolist.rs`: `when` calls `civil_from_days`; `civil` and its `dates_are_gregorian` test are deleted (its four cases move to the new kiln-core test). `crates/fe-vim/Cargo.toml` gains `kiln-core.workspace = true`.
   - fe-workbench `agent_audit.rs`: `rfc3339` calls (or becomes a `use` of) `utc_rfc3339`; `civil` deleted.
   - kiln-platform `crash_report.rs`: same; `civil` deleted.
   - fe-workbench `git_blame.rs` `date`: calls `civil_from_days`; output unchanged (`2026-10-14 09:30 +0200`).
   - fe-workbench `local_history_view.rs`: one cross-platform `stamp` over `local(..)`; both `local_stamp` copies (unix and the `#[cfg(windows)]` twin) deleted. Same fallback text.
   - fe-workbench `plugin_log.rs` `stamp`: over `local(..)`; the unix/Windows `localtime_r`/`localtime_s` branches deleted. Same format and fallback. (`second` is clamped to 59 as `utc_offset` already does: a leap second shows as :59 instead of :60. Accepted.)
   - fe-project `fs_ops.rs` `freedesktop::deletion_date`: `local(now)` with `now` from `SystemTime::now()`; the `libc::time` + `localtime_r` call deleted. `crates/fe-project/Cargo.toml` gains `kiln-core.workspace = true`.
   - `Cargo.lock` changes only for the new direct edges and kiln-platform's dropped libc.
6. New tests in a new file `kiln/crates/kiln-core/src/tests/local_time.rs`, declared in `kiln/crates/kiln-core/src/tests/mod.rs`:
   - `civil_from_days_inverts_days_from_civil`: round trip for every day from 1600-01-01 to 2400-12-31, plus fe-vim's old cases (0 → 1970-01-01, -1 → 1969-12-31, 11_016 → 2000-02-29, 20_795 → 2026-12-08) and 1900-02-28 → 1900-03-01 (no leap day).
   - `local_reads_the_zones_fields`: reruns itself in a child with `TZ=XST-5:30` (the pattern `the_offset_is_the_time_zones` uses) and checks `local(0)` is 1970-01-01 05:30:00 and `local(1_796_698_089)` is 2026-12-08 08:18:09.
   - `utc_rfc3339_is_to_the_millisecond`: `UNIX_EPOCH + 1_796_698_089.123 s` → `2026-12-08T02:48:09.123Z`, and the epoch → `1970-01-01T00:00:00.000Z`.

No behaviour change anywhere: every caller prints exactly what it printed before (leap-second clamp aside).

## Out of scope

- fe-vim keeps taking its offset from the host (`VimState::set_utc_offset`); it doesn't call `utc_offset` itself, so tests can still fake it.
- fe-gpui is untouched (the re-export keeps `kiln_platform::local_time` valid).
- No `chrono`/`time`/`jiff` dependency.

## Checking it

- `cargo nextest run -p kiln-core -p kiln-platform -p fe-vim -p fe-project` and the fe-workbench tests named in the criteria.
- `scripts/check-no-gpui.sh` (runs `check_kiln_boundary.py` too).
- Windows: the gate doesn't build Windows. Run `cargo clippy -p kiln-core --tests --target x86_64-pc-windows-msvc -- -D warnings` (no C deps in kiln-core). fe-workbench's Windows branches are deleted, not changed; if you want to type-check it too, see the C/AR/RC stub recipe (memory `windows-cross-clippy-c-stub`). Record what you ran in `## Implementation notes`.
- `fs_ops.rs`'s `freedesktop` module only builds on Linux: on a Linux host (label `linux-ok`) `cargo nextest run -p fe-project` covers `a_bind_mounted_project_trashes_on_its_own_mount` and the other freedesktop trash tests; on macOS, `cargo clippy -p fe-project --target x86_64-unknown-linux-gnu`.

## Implementation notes

- Reused, moved: `kiln_platform::local_time` (`git mv` to `kiln/crates/kiln-core/src/platform/local_time.rs`, history kept), re-exported as `pub use kiln_core::platform::local_time;` so fe-gpui's `kiln_platform::local_time::utc_offset` is unchanged. `LocalFields` became the public `LocalTime` (`u32` month..second); its private `days_from_civil` is public with `(i64, u32, u32)` arguments. `civil_from_days` is the body of the old copies; `utc_rfc3339` is the shared body of the two `rfc3339` copies.
- `agent_audit.rs` and `crash_report.rs` import it as `utc_rfc3339 as rfc3339`, so their call sites and tests (`times_are_rfc3339_in_utc`, `stamps_are_utc_and_sort`) read unchanged.
- One change to the moved unix `local`: it no longer names `libc::time_t` (musl's libc deprecates the alias, so `cargo clippy --target aarch64-unknown-linux-musl -p kiln-core` failed under `-D warnings`); the type is inferred from `localtime_r`, with `#[allow(clippy::useless_conversion)]` as `time_t` is `i64` on 64-bit targets.
- Checked: `cargo clippy -p kiln-core --tests --target x86_64-pc-windows-msvc -- -D warnings` passes (C5). fe-project's Linux-only `freedesktop` module: no `x86_64-unknown-linux-gnu` target here, so `cargo clippy -p fe-project -p kiln-core --tests --target aarch64-unknown-linux-musl -- -D warnings` with a stub CC/AR (the `windows-cross-clippy-c-stub` recipe) passes; the freedesktop trash tests themselves need a Linux host. fe-workbench's Windows branches were deleted, not type-checked on Windows. `scripts/check-no-gpui.sh` and `check_kiln_boundary.py` pass. The child-process filters in `the_offset_is_the_time_zones` and `local_reads_the_zones_fields` were run by hand: each matches exactly one test, and a wrong `TZ` fails.
- Review round 1 (F1): `deletion_date` turned a clock before the epoch into 1970-01-01, where `libc::time` gave negative seconds. Added `kiln_core::platform::local_time::unix_seconds(SystemTime) -> i64`: signed, floored as `time()` is, saturating; tested by `tests::local_time::unix_seconds_floor_before_the_epoch`. `deletion_date` passes it to `local()`. `local_history_view` and `plugin_log` use `unix_seconds(time).max(0)`, which matches their old `map_or(0, as_secs)` and clamps pre-epoch times to the epoch as before.
- Nothing left over: C1's `rg` finds only kiln-core's `local_time.rs`.
