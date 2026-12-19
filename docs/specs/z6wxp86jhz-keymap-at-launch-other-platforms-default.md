---
task_uid: "01ma5nxhshe2dn49z6wxp86jhz"
task: "T2594"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln tests other_platforms_layers_are_not_resolved_at_start and other_platforms_layers_match_the_eager_ones pass"
    required: true
    manual: false
  - id: "C2"
    text: "fastedit tests config::keymap_report_tests::the_keymap_report_is_logged_after_the_background_run and ::a_reload_mid_report_logs_only_the_newer_keymap pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench shortcuts_editor tests and kiln contributions tests pass, edited only for a changed signature"
    required: true
    manual: false
  - id: "C4"
    text: "PERF.md § Startup records the app callback to window-and-renderer phase before and after over 5 warm file launches on the M3 Max, release (manual)"
    required: true
    manual: false
---

# Keymap at launch: other platforms' default layers resolved only when the Keyboard Shortcuts editor asks, and the keymap report computed on the background executor

## Problem

Two pieces of keymap work run on the main thread at every launch, before the
first window, and their results are rarely or never needed then.

1. Other platforms' keymaps. `kiln::init` ends in `contributions::start`
   (kiln/crates/kiln/src/contributions.rs:1535), which calls
   `keep_platform_layers` (contributions.rs:1517-1531, called at 1543). For each
   OS other than this one it calls `shipped_layers` (contributions.rs:1494):
   `own_layers` reads the shipped keymap again for that OS
   (`config.own_keymap`, contributions.rs:1467) and checks every entry against
   the catalog, then the extensions' layers and the host's keys are resolved for
   it. That is two full keymap resolutions thrown away unless the user opens
   the Keyboard Shortcuts editor and resets or edits a binding: the only
   readers of `SharedKeymap::platform_defaults`
   (kiln/crates/kiln-platform/src/config.rs:360) are
   crates/fe-workbench/src/shortcuts_editor.rs:503 and :1491. `resolve`
   (contributions.rs:1702) does it again on every re-resolve (an extension's
   keymap or menu change, a locale switch).
2. The keymap report. `log_keymap_report` (crates/fastedit/src/config.rs:854,
   called at crates/fastedit/src/main.rs:1396 and on every keymap reload through
   `on_keymap_reload`, config.rs:48) runs `fe_gpui::keymap_report`
   (crates/fe-gpui/src/keymap.rs:99), which is `Keymap::report_with`
   (kiln/crates/kiln-core/src/report.rs:102): an `overrider` check per binding,
   then a pairwise loop over every live binding (report.rs:131-163), and for
   each prefix pair a scan of all live bindings again (`runs`, report.rs:123).
   That is O(n²) in bindings with an O(n) step inside for prefix pairs, on the
   main thread, to write `log::info!` lines.

## Change

1. Make the other platforms' layers lazy. `keep_platform_layers` stops
   resolving them at start and at each re-resolve. Instead the first reader
   asks for them, and they're computed then, from the same config, catalog and
   contributions `shipped_layers` uses now, and kept until the store's defaults
   change (as `platform_defaults` already treats layers given before a change
   as stale). The readers in shortcuts_editor.rs (:503, :1491) get them through
   that lazy path; they may need `cx` to be passed. This platform's layers are
   still the store's own, as today. `SharedKeymap::set_platform_defaults` keeps
   working for crates/fe-workbench/src/shortcuts_editor_tests.rs:150. What the
   readers see must not change: same layers, same order, same diagnostics.
2. Take the keymap report off the main thread. Snapshot the keymap in use (the
   `Arc<kiln_core::Keymap>` `fe_gpui::keymap::current` returns, keymap.rs:93)
   and the report contexts on the main thread, run `report_with` on the
   background executor, and log the issues when it finishes, at the same level
   and in the same words. A reload while a report runs drops the older task, so
   only the newest keymap's report is logged. Add the entry point to fe-gpui
   (for example `keymap_report_task(cx) -> Task<Vec<KeymapIssue>>` beside
   `keymap_report`) and use it from config.rs:854. If `Keymap` turns out not to
   be `Send`, block and say why rather than lowering the log level.
3. Measure on the M3 Max, release, five warm launches before and after, file
   launch: the app callback to "window and renderer created" phase of
   `--perf` (and card 1's `kiln::init` and keymap-report milestones if it has
   landed). Record both in PERF.md § Startup.

## Tests

New file kiln/crates/kiln/tests/platform_layers_lazy.rs (precedent:
kiln/crates/kiln/tests/extension_platform_keys.rs from T306):

- `other_platforms_layers_are_not_resolved_at_start`: after `kiln::init`, no
  other OS's layers have been resolved (count `shipped_layers` calls per OS, or
  observe that nothing is held for them).
- `other_platforms_layers_match_the_eager_ones`: the lazily computed layers
  for each OS equal those `shipped_layers` gives for it, with an extension's
  platform-specific binding among them, and are recomputed after the defaults
  change.

New file crates/fastedit/src/keymap_report_tests.rs, declared from config.rs as `#[cfg(test)] #[path = "keymap_report_tests.rs"] mod keymap_report_tests;`:

- `the_keymap_report_is_logged_after_the_background_run`: `log_keymap_report`
  returns before any issue is logged; after the executor runs, the logged lines
  equal `fe_gpui::keymap_report`'s issues for a keymap with a shadowed and a
  prefix-delayed binding.
- `a_reload_mid_report_logs_only_the_newer_keymap`.

Existing crates/fe-workbench/src/shortcuts_editor_tests.rs and the
contributions.rs tests at 2276, 2315 and 2347 pass, edited only for a changed
signature.

## Implementation notes

- Reused: `SharedKeymap`'s existing staleness rule (this platform's layers
  compared with the store's defaults) for the lazy layers; `shipped_layers`
  itself as the resolver, so the readers see the same layers, order and
  diagnostics; `Config::capabilities(Capabilities::for_os(..))` in the new
  kiln test to get each platform's eager layers from a real `kiln::init`;
  the held-`Task` global pattern (`Watching` in kiln setup.rs) for the
  keymap report.
- `SharedKeymap::platform_defaults` now takes `cx` (the resolver needs the
  app's contributions, extensions and host keys). Besides the files in
  scope, kiln/crates/kiln/tests/extension_platform_keys.rs:72 is edited for
  that signature alone.
- `SharedKeymap::set_platform_resolver` and `held_platforms` are new; the
  test observes laziness through `held_platforms`.
- The extensions' keymap files are still parsed on each platform at start
  and each resolve (`extensions::keymap_layers`, result dropped). That
  keeps each platform's last good version of a file exactly as before: a
  file saved with an error on Linux before the editor first asks must still
  give Linux the version that read. With no extensions it costs nothing;
  the app's own keymap, the expensive part, is no longer read for other
  platforms until asked.
- `kiln::Resolver::config` is an `Rc<Config>` so the resolver can share it
  (`Config` isn't `Clone`).
- `fe_gpui::keymap::keymap_report_task` is reached through the public
  `keymap` module; fe-gpui's lib.rs re-exports are unchanged.
