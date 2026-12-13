---
task_uid: "01m90nvrmyt1yq8250j6zgvy0z"
task: "T805"
rev: 8
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "Plugins are listed, sent events for, and can read or edit a buffer only when its file is inside a trusted workspace root (symlinks resolved), or it is untitled in a trusted window; known limit (spec, follow-up T843): a buffer made reachable by a retargeted symlink that a plugin lists before the next poll may not be followed for events and paint until the next sync (F8)"
    required: true
    manual: false
  - id: "C2"
    text: "A buffer in an untrusted window, or of a file outside every trusted root, has no plugin id; untrusting a root drops its buffers' ids"
    required: true
    manual: false
---

# A plugin with buffer.read or buffer.write reaches every open buffer, in untrusted windows and outside any root: list, read and edit only buffers inside trusted workspace roots (security review 2 P1) (Mac T2304)

Security review 2 (2026-12-01), finding P1. Medium.

## The defect

A plugin's file access is preopens of trusted workspace roots only (`kiln/crates/kiln-plugin/src/fs.rs:134-166`), and `workbench.open_path` / `editor.save` are refused outside them (`crates/fe-workbench/src/plugin_bridge.rs:454-479`). Its buffer access has no such scope: `open_editors` lists every window's file editors with no trust or root filter (`crates/fe-workbench/src/plugin_bridge.rs:637-649`), and `snapshot` (:734-745) and `edit` (:749-782) act on any id from that list.

- A plugin with `buffer.read` reads every open buffer: a window whose root is untrusted, and files outside any root (the user's settings or keymap file, `~/.ssh/config`, another project's `.env`). With a named `net:` host it can send them out. The grant prompt describes reading the workspace's code.
- A plugin with `buffer.write` and no `fs.write` can edit those buffers. `editor.save` refuses, but auto-save takes no account of who made the edit (`crates/fe-workbench/src/auto_save.rs`), so with `editor.auto_save` on (off by default, `crates/fe-config/src/settings.rs:1628-1629`) the plugin's edit is written to a file outside the workspace.

## The fix

One rule, at the bridge: a buffer is visible to plugins only when its file is inside a trusted workspace root (the same roots `plugin_host` preopens, resolved as `authorize.rs` resolves `open_path` targets: symlinks and `..` followed), or it is an untitled buffer in a window whose root is trusted. `open_editors`, `snapshot`, `edit`, buffer events, diagnostics and decorations all go through it; a buffer outside the rule has no id and sends no events. A buffer that leaves the rule (its root untrusted, saved under a path outside) loses its id as a closed one does.

Decision for the user, called out in the handback: this hides loose files (a file opened with no folder, the settings file) from plugins. That matches `fs.read:workspace`. The docs sentence for docs/plugins/authoring.md is follow-up T820 (split out so this card runs beside T806); do not edit docs/plugins here.

## Tests

Regression test, new file `crates/fe-workbench/src/tests/plugin_buffer_scope.rs` declared from `src/tests/mod.rs`, base APIs only (`crate::plugin_bridge::open_editors` is `pub(crate)`): `a_buffer_outside_a_trusted_root_is_not_listed_to_plugins`. A window on a trusted temp root showing `in.rs` from it and a second tab on a file in another temp folder; assert the list holds exactly the buffer of `in.rs`. Further tests in the same file (not regression): an untrusted window's buffers aren't listed; untrusting drops them; `snapshot` of an unlisted id is `None`.

## Conflicts

`plugin_bridge.rs` is in T1710's scope (active): queue behind it.


## USER decision (2026-12-02)

Yes: plugins can't reach loose files (outside any trusted root) or the settings file through buffer.read/buffer.write, matching fs.read:workspace (the proposed answer).

## Known limit (person's decision, 12-13)

Review F8 (medium) is follow-up T843. If an unwatched symlink is retargeted into a trusted root and a plugin lists or reads buffers before the next poll, the newly reachable buffer gets an id, but events and paint don't follow it until an unrelated sync. This is a gap in what a plugin is sent for a buffer it may reach, not a widening of reach: nothing outside a trusted root becomes reachable.

## Implementation notes

- **One rule, in `plugin_bridge`.** `reachable(workbench, editor, roots)`: the editor's window is trusted (`Workbench::root_trusted`) and its file leads inside a trusted window's root, both resolved with the bridge's existing `resolved` (the one `may_save` uses: symlinks and `..` followed, one component at a time), or it is untitled. `open_editors` lists only such editors, so `snapshot`, `edit`, `propose`, `plugin_buffer`, `plugin_open`'s files, the LSP/format bridges, decorations (`plugin_paint::sync`) and diagnostics (`plugin_diagnostics::sync`) take ids from it, and its `BufferIds::retain` drops the id of a buffer that left. A buffer shown in both a trusted and an untrusted window is reached through the trusted one's editor. `may_save` shares the `inside` check (reused, not copied).
- **Commands (review F1).** `Served::run` refuses a plugin's editor command on an active editor plugins don't reach (`may_reach`: `OutsideWorkspace`, or `MissingPath` for an untitled buffer of an untrusted window), so `editor.insert` can't reach a loose file or an untrusted window and auto-save can't write a plugin's edit there.
- **Events (review F2, F4).** `advance`, which every event (changes, saves, selection) and paint's version tracking go through, returns nothing for a buffer plugins no longer reach (`reachable_buffer`, checked live, so a retargeted symlink counts), and asks for a resync: none of its events are sent, even from a drain that runs before the next `open_editors` drops its id. The earlier guest-path check on saves is gone (it read `/C:/…` as a host path on Windows).
- **Following changes (review F3).** `plugin_events` keeps a `Reach` global, set up from `sync` (deferred by every workbench on its editors changing) whether or not a plugin takes events: each workbench window's `TrustChanged`/`RootChanged` and each open editor's file (Save As). On a change it defers `plugin_events::sync` and `plugin_paint::sync` (which runs `plugin_diagnostics::sync`): buffers that left are sent as `BufferClosed` and lose their decorations' provider; those that came in are sent as opened under a new id.
- **Ids replaced (review 2 F6).** `open_editors` asks for a resync whenever it drops an id (`plugin_events::reach_changed`). `follow` treats a followed buffer whose id was replaced since (out of reach and back between two syncs) as closed and opened anew; `drain` and `selection` send nothing for a followed buffer whose id is gone or another (`plugin_bridge::id`), asking for that resync instead.
- **Files changing on disk (review 2-3 F7).** `Reach` also follows each window's project panel `PanelEvent::FsChanged` (its watcher batches, as `run_widget` does), so a symlink in the root retargeted, the buffer untouched, resyncs at once. What no watcher of the root hears of (a link on the way that lies outside the root, `root/a -> /ext/b -> root/c` with `/ext/b` retargeted; the root's own parent folders; a batch the watcher dropped) is caught by `Reach::recheck`: while a plugin is loaded, every 2 s (`RECHECK`) the main thread compares the buffers plugins reach now with those that have an id (`plugin_bridge::reach_moved`, the same `reachable` rule, no cache) and resyncs on a difference. Reads, edits, commands and events check at each call regardless, so the period bounds only how long a buffer that left keeps its event watch, decorations and diagnostics.
- **Remote windows (review F9).** The roots plugins reach are `plugin_host::open_roots`' trusted ones, local windows only, the same as a plugin's `fs` preopens. A remote window's editors are never reachable either, as its paths name a host's files. Test: `a_trusted_remote_root_reaches_no_local_buffer` (a trusted remote window on a path where a local file also sits: neither that local file nor the remote editor is listed).
- **Rebased onto main (2026-12-13)** for rev 7's known limit: main's new `tests/plugin_main_thread_wait.rs` (rev 8 scope) opened its window untrusted, so it now trusts it as the other plugin tests do. F8 is disputed as rev 7's known limit (follow-up T843). `rainbow_variables::tests::a_window_of_a_file_too_big_to_parse_has_its_marks` (a pure fe-syntax test) fails about 1 run in 3 on this machine, unrelated to this card.
- **Diagnostics (review F5).** `plugin_diagnostics::sync` clears plugins' owners' diagnostics from every open editor that isn't listed (`unshow`).
- **Loose files** (no folder, the settings file) are hidden from plugins, per the user's decision of 2026-12-02. The docs sentence is T820.
- **Scope widened** (rev 4-6) to the plugin tests whose windows had no root or an untrusted one (`plugin_bridge_tests.rs`, `plugin_events_tests.rs`, `plugin_paint_tests.rs`, `plugin_host_tests.rs`, `plugin_access_tests.rs`): their window helpers now root the window at the test's folder and trust it; and to `plugin_diagnostics.rs` (+ tests) for F5. `tests/mod.rs` declares the new module.
- The check stats each path's components on the main thread per `open_editors`/`advance` call (no cache, so a retargeted symlink is seen at once), as `may_save` already did per save.
